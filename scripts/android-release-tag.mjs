import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { readAndroidVersion } from './sync-android-project.mjs';

const stable = /^android-v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

/**
 * Walk the checked-out commit's ancestors, ignoring parallel releases, drafts
 * tagged on HEAD, desktop tags and prereleases. The tag rows are version-sorted.
 * @param {string} refs @param {string} ancestors
 */
export function previousAndroidTag(refs, ancestors) {
  const byCommit = new Map();
  for (const line of refs.split(/\r?\n/)) {
    const [name, object, peeled] = line.split('\t');
    const commit = peeled || object;
    if (stable.test(name) && commit && !byCommit.has(commit)) byCommit.set(commit, name);
  }
  for (const hash of ancestors.split(/\r?\n/)) {
    if (byCommit.has(hash)) return byCommit.get(hash);
  }
  return '';
}

/** @param {string} root @param {string} tag @param {string} [pushed] */
export function checkReleaseTag(root, tag, pushed) {
  if (!stable.test(tag) || tag !== 'android-v' + readAndroidVersion(root)) {
    throw new Error('Android release tag must match the shared stable version');
  }
  /** @param {string[]} args */
  const git = (...args) => execFileSync('git', args, {
    cwd: root, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024,
  }).trimEnd();
  const head = git('rev-parse', '--verify', 'HEAD');
  if (head !== git('rev-parse', '--verify', 'refs/tags/' + tag + '^{commit}') ||
      (pushed && (!/^[0-9a-f]{40,64}$/i.test(pushed) ||
        head !== git('rev-parse', '--verify', pushed + '^{commit}')))) {
    throw new Error('Checked out commit differs from the Android release tag or push');
  }
  if (git('rev-parse', '--is-shallow-repository') !== 'false') {
    throw new Error('Android changelog requires full git history');
  }
  return previousAndroidTag(
    git('for-each-ref', '--sort=-version:refname', '--format=%(refname:strip=2)%09%(objectname)%09%(*objectname)', 'refs/tags/android-v*'),
    git('rev-list', '--topo-order', '--skip=1', 'HEAD'),
  );
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  console.log(checkReleaseTag(process.cwd(), process.argv[2],
    process.env.GITHUB_EVENT_NAME === 'push' ? process.env.GITHUB_SHA : undefined));
}

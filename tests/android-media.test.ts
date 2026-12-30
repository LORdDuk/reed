import { describe, expect, it } from 'vitest';
import { checkReedMedia, readReedMedia } from '../scripts/verify-android-media.mjs';

const id = 'io.github.lordduk.reed/ReedSpeech/8';
function sessions(playing: boolean, target = id) {
  return [
    '  Media button session is ' + target + ' (userId=0)',
    '    Another app/Another/7 (userId=0)',
    '      ownerPid=123, ownerUid=7712, userId=0',
    '      active=true',
    '      state=PlaybackState {state=PLAYING(3), position=-1}',
    '    ReedSpeech ' + id + ' (userId=0)',
    '      ownerPid=5555, ownerUid=10213, userId=0',
    '      active=true',
    '      state=PlaybackState {state=' + (playing ? 'PLAYING(3)' : 'PAUSED(2)') + ', position=-1}',
    '  Audio playback (lastly played comes first)',
  ].join('\r\n');
}

function track(uid = 10213, state = 'started') {
  return '  AudioPlaybackConfiguration piid:631 type:android.media.MediaPlayer u/pid:' + uid +
    '/5555 state:' + state + ' attr:AudioAttributes: usage=USAGE_MEDIA content=CONTENT_TYPE_SPEECH';
}

function device() {
  let playing = true;
  const sent: string[] = [];
  const shell = (...args: string[]) => {
    if (args[0] === 'cmd') {
      sent.push(args.join(' '));
      playing = args[3] === 'play';
      return '';
    }
    return args[1] === 'media_session' ? sessions(playing) : (playing ? track() : '');
  };
  return { shell, sent };
}

describe('global Android speech controls', () => {
  it('requires the selected session, its own UID and live speech, excluding prepared clips', () => {
    expect(readReedMedia(sessions(true), [track(), track(10213, 'idle'), track(10152)].join('\n')))
      .toMatchObject({ target: id, uid: '10213', playing: true, tracks: 1 });
    expect(readReedMedia(sessions(true), track(10152)).tracks).toBe(0);
    expect(readReedMedia(sessions(false), track(10213, 'paused')).playing).toBe(false);
    expect(() => readReedMedia(sessions(true, 'null'), track())).toThrow();
    expect(() => readReedMedia(sessions(true, id + '0'), track())).toThrow();
  });

  it('is read-only by default and never tests a different selected app or duplicate players', async () => {
    const { shell, sent } = device();
    await checkReedMedia(shell);
    expect(sent).toEqual([]);
    const duplicate = (...args: string[]) => args[1] === 'audio' ? track() + '\n' + track() : shell(...args);
    await expect(checkReedMedia(duplicate, true)).rejects.toThrow();
    const other = (...args: string[]) => args[1] === 'media_session' ? sessions(true, 'app/Another/7') : shell(...args);
    await expect(checkReedMedia(other, true)).rejects.toThrow();
    expect(sent).toEqual([]);
  });

  it('exercises the global route and observes the track stop and restart', async () => {
    const { shell, sent } = device();
    await checkReedMedia(shell, true);
    expect(sent).toEqual(['cmd media_session dispatch pause', 'cmd media_session dispatch play']);
  });

  it('does not dispatch to a global priority session even when the ordinary button session names Reed', async () => {
    const { shell, sent } = device();
    const priority = 'com.android.server.telecom/HeadsetMediaButton/1';
    const row = 'Global priority session is ' + priority + ' (userId=0)\n';
    const details = '  HeadsetMediaButton ' + priority + ' (userId=0)\n    active=';
    const during = (...args: string[]) => args[1] === 'media_session'
      ? row + details + 'true\n' + sessions(true) : shell(...args);
    await expect(checkReedMedia(during, true)).rejects.toThrow(/优先会话/);
    expect(sent).toEqual([]);
    expect(() => readReedMedia(row + sessions(true), track())).toThrow(/优先会话/);
    expect(readReedMedia(row + details + 'false\n' + sessions(true), track()).tracks).toBe(1);
  });

  it('does not send a follow-up key if another session takes over', async () => {
    const { shell, sent } = device();
    const switchSession = (...args: string[]) => args[1] === 'media_session' && sent.length
      ? sessions(false, 'app/Another/7') : shell(...args);
    await expect(checkReedMedia(switchSession, true)).rejects.toThrow();
    expect(sent).toEqual(['cmd media_session dispatch pause']);
  });
});

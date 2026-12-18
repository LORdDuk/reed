import type { HLJSApi } from 'highlight.js';

let hljsPromise: Promise<HLJSApi> | null = null;

export function loadHighlightJs(): Promise<HLJSApi> {
  if (!hljsPromise) {
    hljsPromise = (async () => {
      const [
        coreMod,
        rust,
        typescript,
        javascript,
        python,
        bash,
        powershell,
        json,
        yaml,
        ini,
        xml,
        css,
        scss,
        sql,
        c,
        cpp,
        csharp,
        go,
        java,
        kotlin,
        swift,
        markdown,
        diff,
        dockerfile,
        makefile,
        latex,
        plaintext,
      ] = await Promise.all([
        import('highlight.js/lib/core'),
        import('highlight.js/lib/languages/rust'),
        import('highlight.js/lib/languages/typescript'),
        import('highlight.js/lib/languages/javascript'),
        import('highlight.js/lib/languages/python'),
        import('highlight.js/lib/languages/bash'),
        import('highlight.js/lib/languages/powershell'),
        import('highlight.js/lib/languages/json'),
        import('highlight.js/lib/languages/yaml'),
        import('highlight.js/lib/languages/ini'),
        import('highlight.js/lib/languages/xml'),
        import('highlight.js/lib/languages/css'),
        import('highlight.js/lib/languages/scss'),
        import('highlight.js/lib/languages/sql'),
        import('highlight.js/lib/languages/c'),
        import('highlight.js/lib/languages/cpp'),
        import('highlight.js/lib/languages/csharp'),
        import('highlight.js/lib/languages/go'),
        import('highlight.js/lib/languages/java'),
        import('highlight.js/lib/languages/kotlin'),
        import('highlight.js/lib/languages/swift'),
        import('highlight.js/lib/languages/markdown'),
        import('highlight.js/lib/languages/diff'),
        import('highlight.js/lib/languages/dockerfile'),
        import('highlight.js/lib/languages/makefile'),
        import('highlight.js/lib/languages/latex'),
        import('highlight.js/lib/languages/plaintext'),
      ]);

      const hljs = coreMod.default;
      hljs.registerLanguage('rust', rust.default);
      hljs.registerLanguage('rs', rust.default);
      hljs.registerLanguage('typescript', typescript.default);
      hljs.registerLanguage('ts', typescript.default);
      hljs.registerLanguage('javascript', javascript.default);
      hljs.registerLanguage('js', javascript.default);
      hljs.registerLanguage('python', python.default);
      hljs.registerLanguage('py', python.default);
      hljs.registerLanguage('bash', bash.default);
      hljs.registerLanguage('sh', bash.default);
      hljs.registerLanguage('shell', bash.default);
      hljs.registerLanguage('powershell', powershell.default);
      hljs.registerLanguage('ps1', powershell.default);
      hljs.registerLanguage('json', json.default);
      hljs.registerLanguage('yaml', yaml.default);
      hljs.registerLanguage('yml', yaml.default);
      hljs.registerLanguage('ini', ini.default);
      hljs.registerLanguage('toml', ini.default);
      hljs.registerLanguage('xml', xml.default);
      hljs.registerLanguage('html', xml.default);
      hljs.registerLanguage('svg', xml.default);
      hljs.registerLanguage('css', css.default);
      hljs.registerLanguage('scss', scss.default);
      hljs.registerLanguage('sql', sql.default);
      hljs.registerLanguage('c', c.default);
      hljs.registerLanguage('cpp', cpp.default);
      hljs.registerLanguage('csharp', csharp.default);
      hljs.registerLanguage('cs', csharp.default);
      hljs.registerLanguage('go', go.default);
      hljs.registerLanguage('java', java.default);
      hljs.registerLanguage('kotlin', kotlin.default);
      hljs.registerLanguage('swift', swift.default);
      hljs.registerLanguage('markdown', markdown.default);
      hljs.registerLanguage('md', markdown.default);
      hljs.registerLanguage('diff', diff.default);
      hljs.registerLanguage('dockerfile', dockerfile.default);
      hljs.registerLanguage('makefile', makefile.default);
      hljs.registerLanguage('latex', latex.default);
      hljs.registerLanguage('tex', latex.default);
      hljs.registerLanguage('plaintext', plaintext.default);
      hljs.registerLanguage('txt', plaintext.default);

      return hljs;
    })();
  }
  return hljsPromise;
}

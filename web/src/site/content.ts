// Single source of truth for site facts. Every number traces to a recorded run
// (docs/implementation-status.md, docs/v2/evidence/). No invented claims.

export const REPO = 'RavaniRoshan/aeris'
export const REPO_URL = `https://github.com/${REPO}`
export const STATUS_URL = `${REPO_URL}/blob/main/docs/implementation-status.md`
export const BENCH_URL = `${REPO_URL}/blob/main/docs/benchmarks.md`
export const VERSION = '0.0.1'
export const fmt = (n: number) => n.toLocaleString('en-US')
export const SITE_ORIGIN = 'https://ravaniroshan.github.io/aeris'

export type Suite = { name: string; passing: number; total: number; note: string }

export const SUITES: Suite[] = [
  {
    name: 'HTML tokenizer (html5lib)',
    passing: 7042,
    total: 7046,
    note: 'Every initial state; 4 inputs contain lone surrogates that cannot be a Rust string.',
  },
  {
    name: 'HTML tree construction (WPT)',
    passing: 1967,
    total: 1973,
    note: '6 cases need script execution during parsing, which is not implemented.',
  },
  {
    name: 'Web Platform Tests — CSS2 reftests',
    passing: 4677,
    total: 6257,
    note: 'Pixel-identical test/reference renders at 800×600. Most failures involve web fonts, which are not loaded yet.',
  },
  {
    name: 'Web Platform Tests — flexbox reftests',
    passing: 593,
    total: 1029,
    note: 'Same harness. Vertical writing modes and @font-face account for much of the rest.',
  },
  {
    name: 'Test262 (ECMAScript)',
    passing: 78459,
    total: 103010,
    note: 'Strict and sloppy runs counted separately. Most failures are unimplemented Temporal, Intl and SharedArrayBuffer globals.',
  },
]

export type ReleaseArtifact = {
  platform: 'linux' | 'windows' | 'macos'
  architecture: string
  format: string
  filename: string
  sizeBytes?: number
  sha256?: string
  signatureStatus: 'unsigned' | 'unknown'
  minimumOs: string
}

export type Release = {
  version: string
  channel: 'preview'
  publishedAt: string
  commit: string
  notes: string[]
  artifacts: ReleaseArtifact[]
  knownIssues: string[]
}

// Built from the actual v0.0.1 release assets (GitHub Release, 2026-12-09) and
// the locally verified dist/ builds. The download page validates this shape at
// build time and falls back to "unavailable" if data is missing/invalid.
export const RELEASES: Release[] = [
  {
    version: '0.0.1',
    channel: 'preview',
    publishedAt: '2026-12-09',
    commit: 'f17ccd9',
    notes: [
      'First public developer preview for Linux x86_64 (X11/XWayland).',
      'Independent Rust engine: HTML parser, CSS cascade, layout, JS engine with GC, sandboxed renderers.',
      'Local files and loopback servers only — Internet access stays disabled until the online security gate is met.',
    ],
    artifacts: [
      {
        platform: 'linux',
        architecture: 'x86_64',
        format: 'tar.gz (portable, per-user install)',
        filename: 'aeris-0.0.1-linux-x86_64.tar.gz',
        sizeBytes: 9582553,
        signatureStatus: 'unsigned',
        minimumOs: 'Linux x86_64 with X11/XWayland; kernel with seccomp',
      },
      {
        platform: 'linux',
        architecture: 'x86_64',
        format: '.deb (Debian/Ubuntu amd64)',
        filename: 'aeris_0.0.1_amd64.deb',
        signatureStatus: 'unsigned',
        minimumOs: 'Debian/Ubuntu amd64; fonts-dejavu-core',
      },
    ],
    knownIssues: [
      'No Internet browsing (loopback/local files only).',
      'No Windows or macOS builds yet.',
      'Unsigned packages; no independent security audit yet.',
      'CSS grid, web fonts, SVG rendering and iframes are missing.',
    ],
  },
]

export const PARTS: { title: string; text: string }[] = [
  {
    title: 'HTML parsing',
    text: 'A streaming tokenizer and tree builder implementing every insertion mode of the WHATWG standard, including foreign content, foster parenting and the adoption agency algorithm.',
  },
  {
    title: 'CSS and layout',
    text: 'Selectors, cascade, custom properties and calc(), then block, inline, table and flex layout with margin collapsing — painted to a CPU rasterizer with font shaping and fallback.',
  },
  {
    title: 'JavaScript',
    text: 'An independent bytecode engine with a precise garbage collector: classes, generators, async functions, modules, Proxy, BigInt, typed arrays and Unicode-aware RegExp.',
  },
  {
    title: 'The DOM',
    text: 'Events with capture and bubble, timers and microtasks, forms with GET and POST, focus, hover, scrolling, fetch(), cookies and localStorage.',
  },
  {
    title: 'Process isolation',
    text: 'Every tab runs in its own renderer process under seccomp and namespaces with no network access of its own. The browser process brokers fonts, subresources and storage.',
  },
  {
    title: 'Resource governor',
    text: 'A governor samples each tab\u2019s memory, then trims or hibernates background tabs under pressure. It never touches the tab you are using or one with unsaved input.',
  },
]

export const LIMITS: string[] = [
  'It does not browse the Internet. Only local files and servers on your own machine load, until the online security gate is met.',
  'It runs on Linux x86_64 with X11 or XWayland. Windows and macOS builds do not exist yet.',
  'No independent security audit has happened, and release files are not signed.',
  'CSS grid, web fonts, SVG content, iframes, the HTTP cache, Intl and Temporal are missing.',
]

export const ROADMAP: { area: string; state: 'Implemented' | 'In progress' | 'Experimental' | 'Proposed'; items: string[] }[] = [
  {
    area: 'Engine',
    state: 'Implemented',
    items: ['HTML tokenizer + tree construction', 'CSS cascade, selectors, variables', 'Block/inline/table/flex layout', 'CPU rasterizer with text shaping'],
  },
  {
    area: 'JavaScript',
    state: 'Implemented',
    items: ['Bytecode interpreter + precise GC', 'Classes, generators, async, modules', 'Proxy, BigInt, typed arrays, RegExp'],
  },
  {
    area: 'JavaScript',
    state: 'In progress',
    items: ['Temporal and Intl APIs', 'More Test262 surface (78459/103010 passing)'],
  },
  {
    area: 'Layout',
    state: 'In progress',
    items: ['CSS grid', 'Web fonts (@font-face)', 'SVG rendering', 'Vertical writing modes'],
  },
  {
    area: 'Platforms',
    state: 'In progress',
    items: ['Windows sandbox + windowing (CI gate green, fail-closed)', 'macOS sandbox + windowing (CI gate green, fail-closed)'],
  },
  {
    area: 'Online security gate',
    state: 'Proposed',
    items: ['Per-OS confinement evidence before any Internet browsing', 'Independent security review before any stable claim'],
  },
]

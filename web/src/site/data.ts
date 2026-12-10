// Facts shown on the site. Every number comes from a recorded run; see
// docs/implementation-status.md in the repository.

export const REPO = 'RavaniRoshan/aeris'
export const REPO_URL = `https://github.com/${REPO}`
export const STATUS_URL = `${REPO_URL}/blob/main/docs/implementation-status.md`
export const VERSION = '0.0.1'

export type Suite = { name: string; passing: number; total: number; note?: string }

export const SUITES: Suite[] = [
  { name: 'html5lib tokenizer', passing: 7042, total: 7042 },
  { name: 'WPT HTML tree construction', passing: 1967, total: 1973 },
  { name: 'Test262 (ECMAScript)', passing: 78459, total: 103010 },
  { name: 'WPT css/CSS2 reftests', passing: 4677, total: 6257 },
  { name: 'WPT css-flexbox reftests', passing: 593, total: 1029 },
]

export const PARTS: { name: string; text: string }[] = [
  {
    name: 'HTML',
    text: 'A spec tokenizer and tree builder covering every insertion mode, with encoding sniffing for UTF-8, windows-1252 and UTF-16.',
  },
  {
    name: 'CSS',
    text: 'Selectors, the cascade, custom properties and calc(), then block, inline, table and flex layout, painted by a CPU rasterizer with text shaping.',
  },
  {
    name: 'JavaScript',
    text: 'An independent bytecode engine with a precise garbage collector: classes, generators, async functions, modules, Proxy, BigInt, typed arrays and Unicode RegExp.',
  },
  {
    name: 'The DOM',
    text: 'Events, timers, forms with GET and POST, focus, hover, scrolling, fetch(), cookies and localStorage.',
  },
  {
    name: 'Isolation',
    text: 'Every tab gets its own renderer process under seccomp and namespaces, with no network access. The browser process brokers every request.',
  },
  {
    name: 'Memory',
    text: 'A resource governor samples tabs, then trims or hibernates background ones under pressure. It never touches the tab you are using or one with unsaved form input.',
  },
]

export const LIMITS = [
  'It does not browse the Internet. Only local files and servers on your own machine load, until the online security gate is met.',
  'It runs on Linux x86_64 with X11 or XWayland. Windows and macOS builds do not exist yet.',
  'No independent security audit has happened, and release files are not signed.',
  'CSS grid, web fonts, SVG, iframes, the HTTP cache, Intl and Temporal are missing.',
]

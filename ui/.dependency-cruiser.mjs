// ui/.dependency-cruiser.mjs
// Rules are ordered from structural to layering. Severity "error" fails CI
// (dependency-cruiser exits with the number of error violations); "warn" is report-only.
export default {
  forbidden: [
    {
      name: 'no-circular',
      severity: 'error',
      comment: 'No import cycles, including type-only imports (tsPreCompilationDeps).',
      from: {},
      to: { circular: true },
    },
    { name: 'not-to-unresolvable', severity: 'error', from: {}, to: { couldNotResolve: true } },
    {
      name: 'no-dead-modules',
      severity: 'error',
      comment: 'Every non-test module under src/ must be reachable from src/index.tsx.',
      from: { path: '^src/index\\.tsx$' },
      to: { path: '^src/', pathNot: '^src/index\\.tsx$', reachable: false },
    },
    // lib/ is the app helpers layer: it may import the UI kit (uikit/) but not pages,
    // App or domain components.
    {
      name: 'lib-not-to-pages-or-app',
      severity: 'error',
      from: { path: '^src/lib/' },
      to: { path: '^src/(pages/|App\\.tsx|components/)' },
    },
    {
      name: 'components-not-to-pages',
      severity: 'error',
      from: { path: '^src/components/' },
      to: { path: '^src/(pages/|App\\.tsx)' },
    },
    // The UI kit is an isolated port (ui/README.md, D252): it may use its own uikit/
    // files and kit dependencies only — never pages, domain components or app lib.
    {
      name: 'uikit-not-to-domain',
      severity: 'error',
      comment: 'ui/src/uikit/** may import only its own files and kit dependencies.',
      from: { path: '^src/uikit/' },
      to: { path: '^src/(pages/|components/|lib/)' },
    },
    {
      name: 'pages-not-to-pages',
      severity: 'error',
      comment: 'Pages are route leaves: no page imports another page.',
      from: { path: '^src/pages/' },
      to: { path: '^src/pages/' },
    },
    {
      name: 'not-to-dev-dep',
      severity: 'error',
      comment: 'Production code must not import devDependencies.',
      from: { path: '^src/' },
      to: { path: 'node_modules/', dependencyTypes: ['npm-dev'] },
    },
    {
      name: 'no-duplicate-dep-types',
      severity: 'warn',
      from: {},
      to: { moreThanOneDependencyType: true },
    },
  ],
  options: {
    // Include `import type` edges: type-only cycles count and every module must be reachable.
    tsPreCompilationDeps: true,
    doNotFollow: { path: 'node_modules' },
    // Tests are excluded from the cruised graph (source file types stay in the rules).
    exclude: { path: 'node_modules|\\.test\\.tsx?$' },
    includeOnly: '^src',
    // REQUIRED with TypeScript 7 (Go tsc has no compiler API): dependency-cruiser cannot
    // read tsconfig extensions, so declare them explicitly. Do NOT set tsConfig.
    enhancedResolveOptions: {
      extensions: ['.ts', '.tsx', '.js', '.jsx', '.json', '.mjs'],
    },
  },
};

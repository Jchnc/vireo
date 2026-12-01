# Vendored: tree-sitter 0.27.2

Unmodified apart from `src/query.c`, where the analysis of a query's patterns is bounded, and
`binding_rust/build.rs`, which defines `LIBWASM_STATIC` for the C code that calls the WebAssembly
runtime. The runtime is linked into the program as a static library, and without the define its
header declares the functions `dllimport` on Windows, which the linker warns about (LNK4217) for
each of the 48 functions it finds defined in the program itself.

`ts_query_new` analyses every pattern against the grammar's parse table, to find the steps
that can fail and the patterns that cannot match at all. For a grammar that lets a node have
many children in many orders, such as KDL's `node`, a pattern that names one of its children
(`(node (identifier) (node_field))`) takes minutes, uses a core for as long, and cannot be
stopped from outside. The patch adds two limits on the analysis states that are advanced,
`MAX_ANALYSIS_WORK` for one pattern and `MAX_ANALYSIS_TOTAL_WORK` for the whole query. A
pattern that goes over is handled as one that goes over the upstream
`MAX_ANALYSIS_ITERATION_COUNT`: the query still compiles, and every step of the pattern is
considered fallible. Patterns that were not rooted and not fully analysed are marked
non-local, which is the safe side.

The limits are far above what real queries need: the most any bundled query takes is about
510,000 states in total (the limits are 1,000,000 and 4,000,000), and a pattern that used to
run for minutes now takes about 0.17 s. They can be changed with `-DMAX_ANALYSIS_WORK=` and
`-DMAX_ANALYSIS_TOTAL_WORK=`.

Drop the patch in the workspace `Cargo.toml` once upstream bounds the analysis by time or by
work.

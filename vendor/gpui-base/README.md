> Vendored into Vireo from gpui-base 0.10.0 (Apache-2.0). Its tests,
> benchmarks and dev-dependencies are left out, and the only change is
> `src/toast.rs`: in a collapsed `ToastStack` a toast behind the front one is
> clipped to the front one's height, so that a taller one does not poke out
> below the stack and only the edge of each back toast shows.

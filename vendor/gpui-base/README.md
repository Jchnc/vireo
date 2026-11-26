> Vendored into Vireo from gpui-base 0.10.0 (Apache-2.0). Its tests,
> benchmarks and dev-dependencies are left out, and the changes are these:
>
> - `src/toast.rs`: in a collapsed `ToastStack` a toast behind the front one
>   is clipped to the front one's height, so that a taller one does not poke
>   out below the stack and only the edge of each back toast shows.
> - `src/occlusion.rs` is new. Windows of the operating system, such as the
>   one that shows a web page, always sit above what GPUI draws, so what the
>   interface opens over them reports the rectangle it covers and the page
>   is cut away there. The toast stack (`src/toast.rs`) and the dialog host
>   (`src/dialog.rs`) report themselves, and so does the positioner that
>   places every popup, menu and tooltip (`src/positioner.rs`); so do the
>   menus and panels of `vireo-ui`, which wrap what they open in
>   `occlusion::covering`.

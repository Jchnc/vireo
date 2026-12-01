> Vendored into Vireo from gpui-component 0.10.0 (Apache-2.0). Its tests and
> dev-dependencies are left out, and the changes are these:
>
> - `src/dialog/dialog.rs`: `DialogShadow` is a global that an application
>   sets to replace the shadow of every dialog. The library hard-codes it
>   and applies it after any style the application gives the dialog, so the
>   surface of a dialog reads it when it is drawn. Without the global the
>   shadow is the library's own.
> - `src/theme/motion.rs`: `DURATION_FAST` (120 ms) and `DURATION_NORMAL`
>   (180 ms) are public, and the theme's motion tokens are built from them.
>   The lengths that were written into components now use them: the
>   notification (400 and 200 ms, sliding 96 px, now 180 and 120 ms and
>   24 px), the dialog (250 ms), the dropdown (150 ms) and the tooltip (150
>   and 200 ms), so that everything moves at one of two speeds.

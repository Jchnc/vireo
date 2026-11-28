> Vendored into Vireo from gpui-component 0.10.0 (Apache-2.0). Its tests and
> dev-dependencies are left out, and the change is this:
>
> - `src/dialog/dialog.rs`: `DialogShadow` is a global that an application
>   sets to replace the shadow of every dialog. The library hard-codes it
>   and applies it after any style the application gives the dialog, so the
>   surface of a dialog reads it when it is drawn. Without the global the
>   shadow is the library's own.

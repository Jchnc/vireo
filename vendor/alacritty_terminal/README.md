> Vendored into Vireo from alacritty_terminal 0.26.0 (Apache-2.0). Its tests
> and dev-dependencies are left out, and the changes are these, all for
> Windows, where the child of a pseudoterminal is watched by the system:
>
> - `src/tty/windows/child.rs`: registering the watcher with the event loop
>   wakes the loop once. A child that ended before the loop registered found
>   no loop to wake, so the end of a short command was never noticed, and
>   its terminal stayed "running" for good.
> - `src/tty/windows/conpty.rs`: the pseudoconsole keeps its own copies of
>   its ends of the pipes, so the copies the parent made are closed once it
>   has them; otherwise the output pipe never ends and the end of the output
>   cannot be known. `ClosePseudoConsole` waits until all the output has been
>   read, so it runs on a thread of its own (`close_in_background`) while the
>   event loop keeps reading.
> - `src/event_loop.rs` (`drain_to_end`): once the child ended, or the loop is
>   shut down, the loop closes the pseudoconsole and reads until the output
>   pipe ends (at most 10 s), which the system does once it has handed over
>   the last of what the child printed. No wait is long enough to know that
>   under load; the end of the pipe is. `EventedPty::close_for_drain` and
>   `output_ended` (in `src/tty/mod.rs` and `src/tty/windows/`) give the loop
>   access to both.
>
> Two more are for Vireo's blocks, on every platform:
>
> - `src/event_loop.rs` (`Tap`, `with_tap`): the loop hands the bytes it read
>   to a `Tap` that drives the parser itself, so Vireo can stop at the marks
>   of the shell integration and read the cursor where each one is.
> - `src/grid/mod.rs` (`dropped_lines`): a count of the lines the grid has
>   dropped for good, from the history limit, a smaller history or a clear.
>   With the size of the history it gives a row number that stays the same
>   while the screen scrolls.

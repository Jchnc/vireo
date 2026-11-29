> Vendored into Vireo from alacritty_terminal 0.26.0 (Apache-2.0). Its tests
> and dev-dependencies are left out, and the changes are these, both for
> Windows, where the child of a pseudoterminal is watched by the system:
>
> - `src/tty/windows/child.rs`: registering the watcher with the event loop
>   wakes the loop once. A child that ended before the loop registered found
>   no loop to wake, so the end of a short command was never noticed, and
>   its terminal stayed "running" for good.
> - `src/event_loop.rs`: once the child ended, the loop reads again until
>   nothing has come for 300 ms (and at most 5 s) instead of reading once.
>   ConPTY hands over the last output of a child some time after it exited,
>   later still when the machine is busy, so a single read could miss the
>   final lines of a short command.

// Waits for a debugger to be attached through the inspector, and never ends by itself.
let ticks = 0;
setInterval(() => {
  ticks += 1;
}, 50);

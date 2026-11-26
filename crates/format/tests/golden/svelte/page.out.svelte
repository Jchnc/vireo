<script>
  import { onMount } from "svelte";
  let count = 0;
  $: doubled = count * 2;
  function inc() {
    count += 1;
  }
</script>

<main class="app big">
  <h1>Hello</h1>
  <button on:click={inc}>Clicked {count}</button>
  {#each items as item (item.id)}
    <li>{item.name}</li>
  {/each}
</main>

<style>
  main {
    padding: 1em;
  }
  :global(body) {
    margin: 0;
  }
</style>

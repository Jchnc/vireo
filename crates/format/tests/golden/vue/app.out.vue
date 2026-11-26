<template>
  <div id="app" class="main wide">
    <h1>{{ msg }}</h1>
    <ul>
      <li v-for="item in items" :key="item.id">{{ item.name }}</li>
    </ul>
    <button @click="count++">Count is: {{ count }}</button>
  </div>
</template>

<script setup lang="ts">
import { ref, computed } from "vue";
const props = defineProps<{ msg: string }>();
const count = ref(0);
const double = computed(() => count.value * 2);
</script>

<style scoped lang="scss">
$color: red;
.a {
  .b {
    color: $color;
    &:hover {
      color: darken($color, 10%);
    }
  }
  :deep(.c) {
    margin: 0;
  }
}
</style>

<style>
.plain {
  margin: 0;
  font: 12px/1.4 sans-serif;
}
</style>

<style lang="less">
@c: #FF0000;
.m(@a; @b: 2) {
  width: @a;
}
.box {
  .m(1px; 2px);
  color: @c;
}
</style>

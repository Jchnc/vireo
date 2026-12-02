interface Task {
  id: number;
  title: string;
  done: boolean;
}

const tasks: Task[] = [
  { id: 1, title: "Write the announcement", done: true },
  { id: 2, title: "Record a short demo", done: false },
];

export function remaining(list: Task[]): number {
  return list.filter((task) => !task.done).length;
}

console.log(`${remaining(tasks)} tasks left`);

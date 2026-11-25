import React, { useState } from "react";
export function Counter({ initial = 0, label, children }) {
  const [count, setCount] = useState(initial);
  return (
    <div className="counter" onClick={() => setCount(count + 1)} data-x="1">
      <h1>
        {label}: {count}
      </h1>
      {count > 3 ? <p>Many</p> : <p>Few</p>}
      {items.map((item) => (
        <Item
          key={item.id}
          {...item}
          onSelect={() => select(item.id)}
          selected={item.id === selectedId}
        />
      ))}
      <input
        type="text"
        value={value}
        onChange={(e) => setValue(e.target.value)}
        disabled
      />
      {/* comment */}
      <>
        text with spaces <b>bold</b>
      </>
      {children}
    </div>
  );
}

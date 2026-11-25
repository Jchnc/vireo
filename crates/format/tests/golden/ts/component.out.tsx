import React, { FC, ReactNode } from "react";
interface Props {
  title: string;
  children?: ReactNode;
  onClose: () => void;
}
export const Dialog: FC<Props> = ({ title, children, onClose }) => {
  const ref = React.useRef<HTMLDivElement>(null);
  return (
    <div ref={ref} role="dialog" aria-label={title}>
      <header>
        <h2>{title}</h2>
        <button onClick={onClose}>×</button>
      </header>
      {children}
    </div>
  );
};
function generic<T extends unknown>(items: T[]) {
  return items as unknown as Array<T>;
}

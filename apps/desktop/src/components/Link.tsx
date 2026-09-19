import type { MouseEvent, ReactNode } from 'react';

import { go } from '../route';

/**
 * A link that navigates inside the app but is still a link.
 *
 * It keeps a real `href`, so the owner can copy it, open it in a new tab, or
 * middle-click it the way every other link on their machine behaves — the
 * modified clicks are handed straight back to the browser.
 */
export function Link({
  to,
  className,
  title,
  children,
  onNavigate,
}: {
  to: string;
  className?: string;
  title?: string;
  children: ReactNode;
  /** Ran in addition to navigating — for state that is not in the URL. */
  onNavigate?: () => void;
}) {
  const click = (e: MouseEvent<HTMLAnchorElement>): void => {
    if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) {
      return;
    }
    e.preventDefault();
    onNavigate?.();
    go(to);
  };
  return (
    <a href={to} className={className} title={title} onClick={click}>
      {children}
    </a>
  );
}

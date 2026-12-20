import type { KeyboardEvent } from 'react';

/** Native modal dialogs may delegate Tab at their edges to the browser chrome. */
export function wrapDialogFocus(event: KeyboardEvent<HTMLDialogElement>) {
  if (
    event.key !== 'Tab' ||
    event.altKey ||
    event.ctrlKey ||
    event.metaKey ||
    event.defaultPrevented
  )
    return;
  const dialog = event.currentTarget;
  if ((event.target as HTMLElement).closest('dialog') !== dialog) return;
  const nodes = [
    ...dialog.querySelectorAll<HTMLElement>(
      'button, a[href], input, select, textarea, summary, [tabindex], [contenteditable="true"]',
    ),
  ].filter(
    (el) =>
      el.tabIndex >= 0 &&
      !el.matches(':disabled') &&
      !el.closest('[inert], [hidden]') &&
      el.getClientRects().length > 0 &&
      getComputedStyle(el).visibility === 'visible',
  );
  const stops = nodes.filter((el) => {
    if (!(el instanceof HTMLInputElement) || el.type !== 'radio' || !el.name) return true;
    const group = nodes.filter(
      (node): node is HTMLInputElement =>
        node instanceof HTMLInputElement &&
        node.type === 'radio' &&
        node.name === el.name &&
        node.form === el.form,
    );
    return (group.find((node) => node.checked) || group[0]) === el;
  });
  const first = stops[0],
    last = stops.at(-1);
  if (!first || !last) return;
  const active = dialog.ownerDocument.activeElement;
  if (event.shiftKey ? active !== first && stops.includes(active as HTMLElement) : active !== last)
    return;
  event.preventDefault();
  (event.shiftKey ? last : first).focus();
}

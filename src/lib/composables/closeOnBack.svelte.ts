import { untrack } from 'svelte';
import { pushState } from '$app/navigation';
import { page } from '$app/state';
import { isMobile } from '$lib/utils/platform';

/**
 * Makes going back close something that covers the screen, like Android's back
 * button does in other apps. It has no effect on desktop.
 */
export function closeOnBack(isOpen: () => boolean, close: () => void) {
  if (!isMobile()) return;

  // How many things were open once this was, or null if it's closed
  let depth: number | null = null;

  $effect(() => {
    const open = isOpen();
    const currentDepth = page.state.depth ?? 0;
    untrack(() => {
      if (open && depth === null) {
        depth = currentDepth + 1;
        pushState('', { depth });
      } else if (open && depth !== null && currentDepth < depth) {
        depth = null;
        close();
      } else if (!open && depth !== null) {
        // Closed some other way, so there's nothing left to go back from
        if (currentDepth >= depth) history.back();
        depth = null;
      }
    });
  });
}

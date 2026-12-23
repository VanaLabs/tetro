'use client';

import { Popover, PopoverTrigger, PopoverContent } from '@/components/ui/popover';
import { createContext, forwardRef, useContext, useState, type ReactNode } from 'react';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';

// BlockNote's inline listbox is clipped by the scrolling editor. Use the same
// portaled, viewport-bounded picker as the other Tetro controls.
const Content = forwardRef<HTMLDivElement, React.ComponentProps<typeof SelectContent>>(
  ({ className, ...props }, ref) => (
    <SelectContent ref={ref} {...props} collisionPadding={10}
      className={`bn-ui-container tetro-block-types ${className ?? ''}`} />
  ),
);
Content.displayName = 'TetroBlockTypes';

export const tetroEditorSelect = { Select, SelectTrigger, SelectValue, SelectItem, SelectContent: Content };

// BlockNote controls its link popover with a one-way "opened" flag. Reset
// only that button when cancelling, leaving the editor selection untouched.
const CancelLink = createContext<(() => void) | null>(null);
export function LinkControl({ children }: { children: ReactNode }) {
  const [revision, setRevision] = useState(0);
  return <CancelLink.Provider key={revision} value={() => setRevision(n => n + 1)}>{children}</CancelLink.Provider>;
}

const EditorPopover = forwardRef<HTMLDivElement, React.ComponentProps<typeof PopoverContent>>(
  ({ className, ...props }, ref) => {
    const cancel = useContext(CancelLink);
    return <PopoverContent {...props} ref={ref} collisionPadding={10}
      onEscapeKeyDown={cancel ?? props.onEscapeKeyDown}
      className={`bn-ui-container bn-shadcn tetro-editor-popover ${className ?? ''}`} />;
  },
);
EditorPopover.displayName = 'TetroEditorPopover';

export const tetroEditorPopover = { Popover, PopoverTrigger, PopoverContent: EditorPopover };

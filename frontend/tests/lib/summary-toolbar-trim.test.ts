import { expect, test } from 'bun:test';
import { getFormattingToolbarItems } from '@blocknote/react';

// Must match TRIMMED_TOOLBAR_ITEMS in BlockNoteSummaryView. If BlockNote renames these, the buttons would come back.
const trimmed = ['textAlignLeftButton', 'textAlignCenterButton', 'textAlignRightButton', 'nestBlockButton', 'unnestBlockButton'];

test('BlockNote still names the toolbar buttons the summary leaves out', () => {
  const keys = getFormattingToolbarItems().map(item => String(item.key));
  for (const key of trimmed) expect(keys).toContain(key);
  // The buttons the summary keeps are still there.
  for (const key of ['blockTypeSelect', 'boldStyleButton', 'italicStyleButton', 'underlineStyleButton', 'strikeStyleButton', 'colorStyleButton', 'createLinkButton']) expect(keys).toContain(key);
});

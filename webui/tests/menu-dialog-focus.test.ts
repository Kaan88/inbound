// Source checks like F04; actual focus and keyboard activation need a browser.
import { describe, expect, it } from 'vitest';
import add from '../src/components/AddMenu.svelte?raw';
import hosts from '../src/components/HostSwitcher.svelte?raw';
import context from '../src/components/ContextMenu.svelte?raw';
import browser from '../src/screens/sites/SiteBrowser.svelte?raw';
import column from '../src/screens/sites/RemoteColumn.svelte?raw';
import confirm from '../src/components/Confirm.svelte?raw';
import ask from '../src/components/AskDialog.svelte?raw';

describe('A18: focus the persistent opener before Dialog captures activeElement', () => {
  it('closes remote menus synchronously before dispatch, including the row action button', () => {
    expect(context).toMatch(/onclose\(\);\s*item\.onselect\?\.\(\)/);
    for (const source of [browser, column]) {
      expect(source).toContain('onclose={closeMenu}');
      expect(source).toMatch(/function moreButton[^}]*openMenu\(row, [^;]*event\.currentTarget as HTMLElement\)/);
      const close = source.split('function closeMenu()')[1].split('\n  }')[0];
      expect(close).toContain('menu?.back');
      expect(close).toContain('back?.focus(');
      expect(close).not.toMatch(/tick\(|await |setTimeout\(/);
    }
  });

  it('returns to the Add arrow or server switcher before picking, adding, editing or removing', () => {
    for (const source of [add, hosts]) {
      expect(source).toContain('bind:this={toggle}');
      expect(source).toMatch(/function closeMenu\(\)[^}]*toggle\?\.focus\(/);
    }
    expect(add).toMatch(/function pick\([^)]*\)\s*{\s*closeMenu\(\);\s*onpick\(kind\)/);
    expect(add).toMatch(/if \(!open\) return;\s*open = false;/); // Direct Add URL keeps its own focus.
    for (const action of ['startAdd', 'startEdit']) {
      expect(hosts).toMatch(new RegExp(`function ${action}\\([^)]*\\)\\s*\\{\\s*closeMenu\\(\\);`));
    }
    expect(hosts).toMatch(/closeMenu\(\);\s*removing = host/);
  });
});

describe('A26: confirmation buttons', () => {
  it('puts the action first but gives Cancel or Keep the only initial focus marker', () => {
    for (const source of [confirm, ask]) {
      const buttons = source.match(/<button\b[^>]*>/g) ?? [];
      expect(buttons).toHaveLength(2);
      expect(buttons[0]).toContain('onclick={onconfirm}');
      expect(buttons[0]).not.toContain('data-autofocus');
      expect(buttons[1]).toContain('onclick={onclose}');
      expect(buttons[1]).toContain('data-autofocus');
    }
  });
});

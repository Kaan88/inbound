// UI audit 2026-12-07 (F01, F04, F05): source-level checks, as the components need a browser to run.
import { describe, expect, it } from 'vitest';
import settings from '../src/screens/SettingsScreen.svelte?raw';
import remotesHome from '../src/screens/sites/RemotesHome.svelte?raw';
import transferList from '../src/screens/sites/TransferList.svelte?raw';
import dialog from '../src/components/Dialog.svelte?raw';

describe('UI audit fixes', () => {
  it('F01: the settings form is inert while a save is in flight', () => {
    expect(settings).toMatch(/<section class="min-w-0" inert=\{saving\}/);
  });
  it('F01: Cancel and Escape do nothing while a save is in flight', () => {
    expect(settings).toMatch(/<button class="btn min-w-20" type="button" disabled=\{saving\} onclick=\{cancel\}>Cancel/);
    expect(settings).toMatch(/event\.key !== 'Escape' \|\| event\.defaultPrevented \|\| leaveTo \|\| saving/);
  });
  it('F04: the Remote Files menus give the focus back when they close, unless focus moved on', () => {
    for (const source of [remotesHome, transferList]) {
      expect(source).toContain('onclose={closeMenu}');
      expect(source).not.toContain('onclose={() => (menuAt = null)}');
      expect(source).toMatch(/function closeMenu\(\)[\s\S]*document\.activeElement !== document\.body\) return;[\s\S]*focus\(\{ preventScroll: true \}\)/);
    }
  });
  it("F04: a remote's menu choices that open a dialog focus the opener first", () => {
    for (const handler of ['onedit', 'onsignin', 'onforget', 'onremove']) expect(remotesHome).toContain(`dialog(() => ${handler}(site))`);
  });
  it('F05: the dialog does not fade or scale under prefers-reduced-motion', () => {
    expect(dialog).toContain('prefers-reduced-motion: reduce');
    expect(dialog).toContain('duration: calm() ? 0 : 140');
    expect(dialog).toContain('duration: calm() ? 0 : 120');
  });
});

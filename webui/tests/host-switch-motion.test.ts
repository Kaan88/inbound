// Source checks for the Svelte views. Stay and Leave also need a browser check.
import { describe, expect, it } from 'vitest';
import app from '../src/App.svelte?raw';
import notice from '../src/components/ArchiveNoticeBar.svelte?raw';
import hosts from '../src/components/HostSwitcher.svelte?raw';
import progress from '../src/components/ProgressBar.svelte?raw';
import list from '../src/screens/ListScreen.svelte?raw';
import settings from '../src/screens/SettingsScreen.svelte?raw';

describe('A3: leaving Settings for another host', () => {
  it('guards return, saved and suggested host links and keeps their handoff URLs', () => {
    const links = hosts.match(/<a\s[^>]*href=\{jump\([^)]*\)\}[^>]*>/g) ?? [];
    expect(links).toHaveLength(3);
    const guard = settings.slice(settings.indexOf('function guardLinks'), settings.indexOf("document.addEventListener('click', guardLinks"));
    expect(hosts).toContain('data-host-switcher>');
    expect(guard).toContain('[data-host-switcher] a[href]');
    expect(guard).toContain('a[href^="#/"]');
    expect(guard).toMatch(/event\.preventDefault\(\)[\s\S]*leaveTo = to/);
  });

  it('can navigate to a full URL after confirmation instead of setting only the hash', () => {
    const go = settings.slice(settings.indexOf('function go('), settings.indexOf('function cancel('));
    expect(go).toMatch(/discard\(\);[\s\S]*await tick\(\);\s*location\.assign\(to\)/);
  });
});

describe('A29: reduced motion', () => {
  it('allows zero duration for the archive notice and reordered rows', () => {
    expect(notice).toContain('transition:fade={{ duration: prefersReducedMotion.current ? 0 :');
    expect(list).toContain('animate:flip={{ duration: prefersReducedMotion.current ? 0 :');
  });

  it('only animates progress and the narrow drawer when motion is allowed', () => {
    expect(progress).toContain('motion-safe:animate-pulse');
    expect(progress).toContain('motion-safe:transition-[clip-path]');
    expect(progress).not.toMatch(/\sduration-500\b/);
    expect(app).toMatch(/(?:max-md:motion-safe|motion-safe:max-md):transition-transform/);
  });
});

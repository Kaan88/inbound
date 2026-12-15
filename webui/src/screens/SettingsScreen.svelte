<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import Dialog from '../components/Dialog.svelte';
  import FolderField from '../components/FolderField.svelte';
  import Icon from '../components/Icon.svelte';
  import ExtensionLinks from '../components/ExtensionLinks.svelte';
  import { pairedExtensionsLine } from '../lib/extensionLinks';
  import { requestJson } from '../lib/requestJson';
  import { dateTime } from '../lib/format';
  import { newUuid } from '../lib/ids';
  import { askNotifyPermission, notifyEnabled, notifySupported, storeNotify } from '../lib/notify';
  import {
    mergeEditedSettings, archiveChanges, captureLabel, archiveConflictLabels, archiveDestinationLabels, archiveValues, categoryLabel, categoryNames, formFrom, friendlyRefusal, heldLeave,
    connectionsPerDownloadHint, connectionsPerServerHint, perSiteLimitsHint, isUnsupportedReply, nextRowKey, problemsText, proxyTypes, torrentEncryptions, torrentFoldersHint, torrentSameFolders, torrentSortByKind, torrentWhereGoes, validateAll, type ArchiveValues, type OptionsForm, type OptionsPage, type Problem,
  } from '../lib/settingsRules';
  import { hostKindOf } from '../lib/hostKind';
  import { tickUntil } from '../lib/ticker';
  import Confirm from '../components/Confirm.svelte';
  import { providerNameOf } from '../lib/remote';
  import { torrentProvider } from '../lib/torrents';
  import { networkLines, type TorrentNetwork } from '../lib/torrentOptions';
  import { store, type Theme } from '../lib/store.svelte';
  import type { ArchiveSettings, Settings } from '../lib/types';
  import ProviderAccount from './ProviderAccount.svelte';

  // Options: one draft for every page, saved together by OK or Apply and dropped by Cancel, like the desktop's window.
  // Sign-in and paired browsers act at once (they are not settings of the download manager).
  // A provider's account page is `provider:<id>`, one for each account the server has. Its buttons act at once.
  type Page = OptionsPage | `provider:${string}`;
  type PageEntry = { key: Page; label: string };

  // My provider can ask for its account page.
  let page = $state<Page>((store.settingsPage as Page | null) ?? 'general');
  store.settingsPage = null;
  let form = $state<OptionsForm | null>(null);
  let baseline = '';
  // The settings the form was made from: OK and Apply send only what the form changed since, onto the current ones.
  let opened: Settings | null = null;
  let themeChoice = $state<Theme>(store.theme);
  let notifyChoice = $state(notifyEnabled());
  let notifyBase = notifyEnabled();
  let message = $state('');
  let saving = $state(false);
  let leaveTo = $state<string | null>(null);
  // Every problem of the last OK or Apply, checked again as the boxes change, so a mark goes once it is put right (U-WU-12).
  let problems = $state<Problem[]>([]);
  const invalid = (field: string) => (problems.some((problem) => problem.field === field) ? 'true' : undefined);
  const pageHasProblem = (key: string) => problems.some((problem) => problem.page === key);
  // The Windows app's web UI can't change what reaches beyond the downloads (folders, proxy, logins, capture): those are
  // shown as they are, set in the app on the PC (U-WR-14).
  const pcOnly = $derived(hostKindOf(store.model.hello?.hostKind) === 'windows');
  const pcOnlyNote = 'Set in the app on the PC. A browser can only look at it here.';
  // Options > Torrents: the Windows app's TorrentOptionsPage. Where they go is asked only when an account takes torrents too.
  const torrentAccount = $derived(torrentProvider(store.has('remote'), store.model.accounts));
  // The port as the engine last used it (torrent.network): read once each time the page opens, never polled.
  let network = $state<TorrentNetwork | null>(null);
  let networkProblem = $state('');
  $effect(() => {
    if (page !== 'torrents' || store.connection !== 'open') return;
    untrack(() => {
      networkProblem = '';
      void store.ask<TorrentNetwork>('torrent.network', {}).then((result) => (network = result)).catch((error) => {
        network = null;
        networkProblem = isUnsupportedReply(text(error)) ? '' : text(error);
      });
    });
  });
  const portLines = $derived(form ? networkLines({ pcOnly, settings: store.model.settings, network }) : []);

  // Extraction: read from the server when the screen opens; its page shows only where the server extracts.
  let archiveState = $state<'loading' | 'ready' | 'failed' | 'unsupported'>('loading');
  let archiveError = $state('');
  let archiveSaved = $state<ArchiveSettings | null>(null);
  let archiveForm = $state<ArchiveValues | null>(null);
  let archiveBase = '';
  let tool = $state<{ found: boolean; path?: string; message: string } | null>(null);

  const pages = $derived<PageEntry[]>([
    { key: 'general', label: 'General' },
    { key: 'saveto', label: 'Save to' },
    { key: 'downloads', label: 'Downloads' },
    { key: 'connection', label: 'Connection' },
    { key: 'proxy', label: 'Proxy' },
    { key: 'logins', label: 'Site logins' },
    ...(store.has('torrents') ? [{ key: 'torrents' as OptionsPage, label: 'Torrents' }] : []),
    { key: 'updates', label: 'Updates' },
    ...(store.has('remote') ? store.model.accounts.map((account) => ({ key: `provider:${account.provider}` as Page, label: `${providerNameOf(account)} account` })) : []),
    ...(archiveState === 'ready' || archiveState === 'failed' ? [{ key: 'extraction' as OptionsPage, label: 'Extraction' }] : []),
    { key: 'signin', label: 'Sign-in and browsers' },
  ]);
  $effect(() => {
    // An account page waits for the accounts to arrive before it counts as gone.
    if (!pages.some((p) => p.key === page) && !(page.startsWith('provider:') && store.model.accounts.length === 0)) page = 'general';
  });

  const dirty = $derived(
    !!form && (JSON.stringify(form) !== baseline || themeChoice !== store.theme || notifyChoice !== notifyBase || (archiveForm !== null && JSON.stringify(archiveForm) !== archiveBase)),
  );

  function loadForm() {
    const settings = store.model.settings;
    if (!settings) return;
    opened = JSON.parse(JSON.stringify(settings)) as Settings;
    form = formFrom(JSON.parse(JSON.stringify(settings)) as Settings);
    baseline = JSON.stringify(form);
  }
  $effect(() => {
    if (!form && store.model.settings) loadForm();
  });
  // The header's theme button changes the theme too; the box follows it.
  $effect(() => {
    themeChoice = store.theme;
  });

  function showArchive(saved: ArchiveSettings) {
    archiveSaved = saved;
    archiveForm = archiveValues(saved);
    archiveBase = JSON.stringify(archiveForm);
  }

  let archiveBusy = $state(false);
  async function loadArchive() {
    // A retry keeps the page it is on; only the first read hides the page.
    if (archiveState !== 'failed' && archiveState !== 'ready') archiveState = 'loading';
    archiveBusy = true;
    archiveError = '';
    try {
      const result = await store.ask<{ settings?: ArchiveSettings; tool?: { found: boolean; path?: string; message: string } }>('archive.settings.get', {});
      if (!result.settings) throw new Error('The server sent no extraction settings.');
      showArchive(result.settings);
      tool = result.tool ?? null;
      archiveState = 'ready';
    } catch (error) {
      const text = error instanceof Error ? error.message : String(error);
      archiveError = text;
      archiveState = isUnsupportedReply(text) ? 'unsupported' : 'failed';
    } finally {
      archiveBusy = false;
    }
  }
  onMount(() => void loadArchive());

  function text(error: unknown): string {
    return error instanceof Error ? error.message : String(error);
  }

  const pageLabel = (key: OptionsPage) => pages.find((entry) => entry.key === key)?.label ?? key;

  function check(): Problem[] {
    if (!form) return [];
    const draft = $state.snapshot(form) as OptionsForm;
    const archive = archiveSaved && archiveForm ? { saved: archiveSaved, values: $state.snapshot(archiveForm) as ArchiveValues } : null;
    return validateAll(draft, archive, { pcOnly });
  }
  $effect(() => {
    if (problems.length === 0 || !form) return;
    void JSON.stringify(form);
    void JSON.stringify(archiveForm);
    const now = check();
    if (JSON.stringify(now) !== JSON.stringify(problems)) {
      problems = now;
      message = problemsText(now, pageLabel);
    }
  });

  async function save(): Promise<boolean> {
    if (!form || saving) return false;
    message = '';
    const focusBefore = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    saving = true;
    try {
      const draft = $state.snapshot(form) as OptionsForm;
      const archive = archiveSaved && archiveForm ? { saved: archiveSaved, values: $state.snapshot(archiveForm) as ArchiveValues } : null;
      problems = check();
      if (problems.length > 0) {
        message = problemsText(problems, pageLabel);
        // The first problem's page opens with its box focused; the others are marked in the page list.
        const first = problems[0];
        page = first.page;
        if (first.field) void tick().then(() => document.getElementById(first.field!)?.focus());
        return false;
      }
      try {
        // Onto the settings as the server holds them now, not the copy this page read: see mergeEditedSettings.
        const current = await store.currentSettings();
        const copy = mergeEditedSettings(current, opened ?? current, JSON.parse(baseline) as OptionsForm, draft);
        await store.ask('settings.update', { settings: copy });
      } catch (error) {
        message = friendlyRefusal(text(error));
        return false;
      }
      let extractionProblem = '';
      if (archive) {
        const { update } = archiveChanges(archive.saved, archive.values);
        if (update) {
          try {
            const result = await store.ask<{ settings?: ArchiveSettings }>('archive.settings.set', update);
            if (result.settings) showArchive(result.settings);
          } catch (error) {
            extractionProblem = text(error);
          }
        }
      }
      store.setTheme(themeChoice);
      storeNotify(notifyChoice);
      notifyBase = notifyChoice;
      // What the server kept (a moved default folder moves the category folders under it), not what was typed.
      loadForm();
      if (extractionProblem) {
        message = `The other settings were saved. Extraction settings: ${extractionProblem}`;
        page = 'extraction';
        return false;
      }
      store.toast('Options saved.');
      return true;
    } finally {
      saving = false;
      // An inert page drops the focus; put it back on the control that had it.
      void tick().then(() => { if (focusBefore?.isConnected && document.activeElement === document.body) focusBefore.focus(); });
    }
  }

  async function ok() {
    if (await save()) go('#/all');
  }

  function discard() {
    loadForm();
    themeChoice = store.theme;
    notifyChoice = notifyBase;
    if (archiveSaved) showArchive(archiveSaved);
    message = '';
  }

  async function go(to: string) {
    leaveTo = null;
    discard();
    // Let the dirty effect remove beforeunload before navigating to another host.
    await tick();
    location.assign(to);
  }

  function cancel() {
    if (dirty) leaveTo = '#/all';
    else go('#/all');
  }

  // Leaving with changes typed asks first: a click on a link to another screen, Escape, Cancel, or closing the tab.
  function guardLinks(event: MouseEvent) {
    if (!dirty || event.defaultPrevented || event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    const link = (event.target as Element | null)?.closest?.('a[href^="#/"], [data-host-switcher] a[href]');
    const to = link?.getAttribute('href');
    if (!to || to === '#/settings') return;
    event.preventDefault();
    event.stopPropagation();
    // The captured click won't reach the switcher. Restore its toggle before Dialog records focus.
    link?.closest('[data-host-switcher]')?.dispatchEvent(new Event('inbound-before-switch'));
    leaveTo = to;
  }
  $effect(() => {
    document.addEventListener('click', guardLinks, true);
    return () => document.removeEventListener('click', guardLinks, true);
  });
  // Browser Back or Forward while there are unsaved changes: put the page address back and ask first. The shell asks
  // this guard before it swaps the screen (a listener of its own here would run after the shell's).
  $effect(() => {
    if (!dirty) return;
    const guard = (event: HashChangeEvent) => {
      const to = heldLeave(event.newURL, true, leaveTo !== null);
      if (to === null) return false;
      history.pushState(null, '', event.oldURL);
      leaveTo = to;
      return true;
    };
    store.leaveGuard = guard;
    return () => {
      if (store.leaveGuard === guard) store.leaveGuard = null;
    };
  });
  $effect(() => {
    if (!dirty) return;
    const warn = (event: BeforeUnloadEvent) => event.preventDefault();
    addEventListener('beforeunload', warn);
    return () => removeEventListener('beforeunload', warn);
  });

  function keydown(event: KeyboardEvent) {
    if (event.key !== 'Escape' || event.defaultPrevented || leaveTo || saving) return;
    if (document.querySelector('[role="dialog"]') || (event.target as HTMLElement | null)?.tagName === 'SELECT') return;
    cancel();
  }

  async function toggleNotify(on: boolean, box: HTMLInputElement) {
    if (on && !(await askNotifyPermission())) {
      notifyChoice = false;
      box.checked = false; // the state stays false, so Svelte would not untick the box itself
      message = notifySupported()
        ? 'This browser did not allow notifications. Allow them for this site in the browser, then tick the box again.'
        : "This browser can't show notifications for this page.";
      return;
    }
    notifyChoice = on;
  }

  // Favorite folders
  function moveFavorite(at: number, by: number) {
    if (!form) return;
    const to = at + by;
    if (to < 0 || to >= form.favorites.length) return;
    const [row] = form.favorites.splice(at, 1);
    form.favorites.splice(to, 0, row);
  }

  // Site logins: a password is write-only; an empty one keeps what is saved.
  function addLogin() {
    form?.logins.push({ id: newUuid(), site: '', username: '', password: '', hasPassword: false, isNew: true, removed: false, originalSite: '', originalUser: '' });
  }
  function removeLogin(index: number) {
    if (!form) return;
    const row = form.logins[index];
    if (row.isNew) form.logins.splice(index, 1);
    else {
      row.removed = !row.removed;
      if (row.removed) row.password = '';
    }
  }

  const manualProxy = $derived(form?.proxy.mode === 'manual');

  // Sign-in and paired apps
  let current = $state('');
  let next = $state('');
  let repeat = $state('');
  let keepPaired = $state(false);
  let passwordFromEnvironment = $state(false);
  let pairing = $state<{ code: string; expiresAt: string } | null>(null);
  let pairingBusy = $state(false);
  let now = $state(Date.now());
  let tokens = $state<{ id: string; name: string; createdAt: string; lastUsedAt?: string; role?: string }[]>([]);
  const roleNames: Record<string, string> = { extension: 'Browser extension', remoteClient: 'Desktop app' };
  // The clock runs only while a pairing code is showing.
  $effect(() => tickUntil(pairing ? Date.parse(pairing.expiresAt) : 0, 1000, (time) => (now = time)));

  function json<T>(path: string, problem: string, init?: RequestInit): Promise<T> {
    return requestJson<T>(path, problem, { ...init, headers: { 'Content-Type': 'application/json' } });
  }

  async function loadSignIn() {
    try {
      const status = await json<{ passwordFromEnvironment: boolean }>('/api/auth/status', "Couldn't load sign-in settings.");
      passwordFromEnvironment = status.passwordFromEnvironment;
      tokens = (await json<{ tokens: typeof tokens }>('/api/auth/tokens', "Couldn't load paired apps.")).tokens;
    } catch (error) {
      store.toast(error instanceof Error ? error.message : String(error), 'error');
    }
  }
  $effect(() => {
    if (page === 'signin') void loadSignIn();
  });
  // UI.R41, review: General's Browser extension section says whether an extension is paired. Quietly: without the list
  // the section shows the links alone.
  $effect(() => {
    if (page === 'general') void loadPairedQuietly();
  });
  async function loadPairedQuietly() {
    try {
      tokens = (await json<{ tokens: typeof tokens }>('/api/auth/tokens', "Couldn't load paired apps.")).tokens;
    } catch {
      // No list, no line.
    }
  }

  async function changePassword() {
    try {
      const result = await json<{ unpaired?: number }>('/api/auth/password', "Couldn't confirm the password change.", {
        method: 'POST', body: JSON.stringify({ current, password: next, keepPairedBrowsers: keepPaired }),
      });
      current = '';
      next = '';
      repeat = '';
      keepPaired = false;
      const unpaired = result.unpaired ?? 0;
      store.toast(unpaired > 0
        ? `Password changed. Other browsers were signed out and ${unpaired} paired app${unpaired === 1 ? ' was' : 's were'} removed.`
        : 'Password changed. Other browsers were signed out.');
      void loadSignIn();
    } catch (error) {
      store.toast(error instanceof Error ? error.message : String(error), 'error');
    }
  }

  async function pair() {
    if (pairingBusy || pairing) return;
    pairingBusy = true;
    try {
      pairing = await json<{ code: string; expiresAt: string }>('/api/auth/pairing/code', "Couldn't get a pairing code.", { method: 'POST', body: '{}' });
    } catch (error) {
      store.toast(error instanceof Error ? error.message : String(error), 'error');
    } finally {
      pairingBusy = false;
    }
  }

  async function finishPairing() {
    if (pairingBusy || !pairing) return;
    pairingBusy = true;
    try {
      await json('/api/auth/pairing/code', "Couldn't confirm the pairing code was cancelled.", { method: 'DELETE' });
      pairing = null;
      void loadSignIn();
    } catch (error) {
      store.toast(text(error), 'error');
    } finally {
      pairingBusy = false;
    }
  }

  type Token = (typeof tokens)[number];
  let removingToken = $state<Token | null>(null);
  const hostWord = $derived(pcOnly ? 'this PC' : 'the server');
  /** What the paired thing is, in words: a desktop app or a browser extension. */
  const kindOf = (token: Token) => (token.role === 'remoteClient' ? 'desktop app' : 'browser extension');

  async function revoke(token: Token) {
    removingToken = null;
    try {
      await json(`/api/auth/tokens/${encodeURIComponent(token.id)}`, "Couldn't confirm the app was unpaired.", { method: 'DELETE' });
      tokens = tokens.filter((t) => t.id !== token.id);
      store.toast(`${token.name}: that ${kindOf(token)} can no longer reach ${hostWord}.`);
    } catch (error) {
      store.toast(error instanceof Error ? error.message : String(error), 'error');
    }
  }

  // T14.B1: where torrents go now, as the boxes below are changed. A browser session never counts the last folder used.
  const torrentWhere = $derived(
    form
      ? torrentWhereGoes({
          useTorrentCategoryFolders: form.useTorrentCategoryFolders,
          torrentCategoryFoldersRoot: form.torrentFolder,
          useCategoryFolders: form.useCategoryFolders,
          defaultDownloadDirectory: form.defaultDownloadDirectory,
        })
      : '',
  );

  const pairLeft = $derived(pairing ? Math.max(0, Math.round((Date.parse(pairing.expiresAt) - now) / 1000)) : 0);
  $effect(() => {
    if (pairing && pairLeft === 0) {
      pairing = null;
      void loadSignIn();
    }
  });
</script>

<svelte:window onkeydown={keydown} />

{#snippet section(title: string)}<h2 class="mt-2 text-[14px] font-semibold">{title}</h2>{/snippet}

<div class="flex min-h-full flex-col">
<div class="mx-auto grid w-full max-w-5xl flex-1 grid-cols-1 content-start gap-4 px-4 py-4 md:grid-cols-[200px_minmax(0,1fr)]">
  <nav aria-label="Options pages">
    <select class="field md:hidden" bind:value={page} aria-label="Options page">
      {#each pages as p (p.key)}<option value={p.key}>{p.label}{pageHasProblem(p.key) ? ' (needs fixing)' : ''}</option>{/each}
    </select>
    <ul class="hidden space-y-0.5 md:block">
      {#each pages as p (p.key)}
        <li><button class="touch-row flex w-full items-center gap-2 rounded px-3 py-1.5 text-left text-[13px] {page === p.key ? 'bg-selected font-semibold' : 'hover:bg-hover'}" aria-current={page === p.key ? 'page' : undefined} onclick={() => (page = p.key)}>
          <span class="min-w-0 flex-1">{p.label}</span>
          {#if pageHasProblem(p.key)}<Icon name="alert" size={14} class="shrink-0 text-icon-danger" /><span class="sr-only">(needs fixing)</span>{/if}
        </button></li>
      {/each}
    </ul>
  </nav>

  <!-- F01: no edits while a save is in flight, so what is saved is what the form holds afterwards. -->
  <section class="min-w-0" inert={saving} aria-busy={saving}>
    {#if !form}
      <p class="text-muted">Loading…</p>
    {:else if page === 'general'}
      <h1 class="mb-3 text-[18px] font-semibold">General</h1>
      <div class="grid max-w-xl gap-3">
        {@render section('Startup')}
        <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={form.autoResume} /> {store.texts.resumeOnStart}</label>
        {@render section('Window')}
        <div class="max-w-xs">
          <label class="label" for="set-theme">Theme</label>
          <select id="set-theme" class="field" bind:value={themeChoice}>
            <option value="system">Same as system</option>
            <option value="light">Light</option>
            <option value="dark">Dark</option>
          </select>
          <p class="hint mt-1">This browser only.</p>
        </div>
        {@render section('Browser downloads')}
        <label class="flex items-center gap-2 text-[13px] {pcOnly ? 'opacity-60' : ''}"><input type="checkbox" bind:checked={form.browserIntegration} disabled={pcOnly} /> {captureLabel(store.model.hello?.hostKind)}</label>
        {#if pcOnly}<p class="hint flex items-start gap-1.5"><Icon name="lock" size={13} class="mt-0.5 shrink-0" /> {pcOnlyNote}</p>{/if}
        {@render section('Browser extension')}
        <ExtensionLinks hostKind={store.model.hello?.hostKind} paired={pairedExtensionsLine(tokens)} />
      </div>
    {:else if page === 'saveto'}
      <h1 class="mb-3 text-[18px] font-semibold">Save to</h1>
      {#if pcOnly}<p class="card mb-3 flex max-w-xl items-start gap-2 bg-highlight p-3 text-[13px]"><Icon name="lock" size={15} class="mt-0.5 shrink-0" /> The folders are set in the app on the PC: a browser may only use them. Category names and file types can be changed here.</p>{/if}
      <div class="grid max-w-xl gap-3">
        <FolderField id="set-folder" label="Default download folder" bind:value={form.defaultDownloadDirectory} disabled={pcOnly} hint="New downloads go here unless you choose another folder." />
        {@render section('Folders by category')}
        <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={form.useCategoryFolders} /> Save downloads to a folder for their category</label>
        <p class="hint">Downloads of these types go to their own folder. Leave a field empty to use the default folder. Turned off, every download goes to the default folder, and so do torrents when the torrent folder is empty.</p>
        {#each categoryNames as name (name)}
          <FolderField id="cat-{name}" label={categoryLabel(name)} bind:value={form.categoryFolders[name]} placeholder="Use the default folder" disabled={pcOnly || !form.useCategoryFolders} />
        {/each}

        {#if form.useTorrentCategoryFolders !== null}
          {@render section('Torrent folders')}
          <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={form.useTorrentCategoryFolders} /> {torrentSortByKind}</label>
          <FolderField id="set-torrent-folder" label="Torrent folder" bind:value={form.torrentFolder} placeholder={torrentSameFolders} disabled={pcOnly} />
          <p class="hint" aria-live="polite">{torrentWhere}</p>
          <p class="hint">{torrentFoldersHint}</p>
        {/if}

        {#if form.customCategories.length > 0}
          {@render section('Custom categories')}
          {#each form.customCategories as category (category.id)}
            <details class="card {category.removed ? 'opacity-55' : ''}">
              <summary class="cursor-pointer px-3 py-2 text-[13px] font-semibold">{category.name || 'Unnamed category'}{category.removed ? ' (will be removed)' : ''}</summary>
              <div class="grid gap-3 border-t border-divider p-3">
                <div><label class="label" for="cc-name-{category.id}">Name</label><input id="cc-name-{category.id}" class="field" bind:value={category.name} /></div>
                <div><label class="label" for="cc-ext-{category.id}">File extensions (space separated)</label><input id="cc-ext-{category.id}" class="field font-mono" bind:value={category.extensions} spellcheck="false" /></div>
                <FolderField id="cc-folder-{category.id}" label="Destination folder (optional)" bind:value={category.folder} disabled={pcOnly} hint={pcOnly ? 'Set in the app on the PC.' : ''} />
                <div class="flex justify-end"><button class="btn-danger" type="button" onclick={() => (category.removed = !category.removed)}>{category.removed ? 'Undo removal' : 'Remove category'}</button></div>
              </div>
            </details>
          {/each}
        {/if}

        <fieldset class="contents" disabled={pcOnly}>
        {@render section('Favorite folders')}
        <p class="hint">Named folders offered first wherever a folder is chosen. A name left empty becomes the folder's own name.</p>
        <ul class="grid gap-3">
          {#each form.favorites as favorite, i (favorite.key)}
            <li class="card grid gap-2 p-3 sm:grid-cols-[160px_minmax(0,1fr)_auto] sm:items-end">
              <div><label class="label" for="fav-name-{favorite.key}">Name</label><input id="fav-name-{favorite.key}" class="field" bind:value={favorite.name} /></div>
              <FolderField id="fav-path-{favorite.key}" label="Folder" bind:value={favorite.path} />
              <div class="flex gap-1">
                <button class="btn-icon border border-divider" type="button" title="Move up" aria-label="Move up" disabled={i === 0} onclick={() => moveFavorite(i, -1)}><Icon name="chevron-up" size={16} /></button>
                <button class="btn-icon border border-divider" type="button" title="Move down" aria-label="Move down" disabled={i === form.favorites.length - 1} onclick={() => moveFavorite(i, 1)}><Icon name="chevron-down" size={16} /></button>
                <button class="btn-icon border border-divider" type="button" title="Remove" aria-label="Remove favorite" onclick={() => form?.favorites.splice(i, 1)}><Icon name="trash" size={16} /></button>
              </div>
            </li>
          {:else}
            <li class="hint">No favorites yet.</li>
          {/each}
        </ul>
        <div><button class="btn" type="button" onclick={() => form?.favorites.push({ key: nextRowKey(), name: '', path: '' })}><Icon name="add" size={15} class="text-icon-info" /> Add favorite</button></div>
        </fieldset>
      </div>
    {:else if page === 'downloads'}
      <h1 class="mb-3 text-[18px] font-semibold">Downloads</h1>
      <div class="grid max-w-xl gap-3">
        {@render section('When a download finishes')}
        <div>
          <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" checked={notifyChoice} disabled={!notifySupported()} onchange={(event) => void toggleNotify(event.currentTarget.checked, event.currentTarget)} /> Show a notification when a download finishes</label>
          <p class="hint mt-1">This browser only, while this page is open. The browser asks to allow notifications when you turn it on.</p>
        </div>
        <div>
          <label class="label" for="set-post">Run this program after each download</label>
          <input id="set-post" class="field font-mono" readonly value={store.model.settings?.postDownloadCommand || ''} placeholder="(nothing)" />
          <p class="hint mt-1">It gets the finished file's full path as its only argument.</p>
          {#if store.model.settings?.postDownloadCommandProblem}<p class="hint mt-1 text-error">{store.model.settings.postDownloadCommandProblem}</p>{/if}
          <p class="hint mt-1 flex items-start gap-1.5"><Icon name="lock" size={13} class="mt-0.5 shrink-0" /> {store.texts.postProgramNote}</p>
        </div>
      </div>
    {:else if page === 'connection'}
      <h1 class="mb-3 text-[18px] font-semibold">Connection</h1>
      <div class="grid max-w-xl gap-3 sm:grid-cols-2">
        <div><label class="label" for="set-concurrent">Maximum simultaneous downloads</label><input id="set-concurrent" class="field" type="number" min="1" max="16" required bind:value={form.maxConcurrentDownloads} aria-invalid={invalid('set-concurrent')} /></div>
        <div class="sm:col-span-2">
          <label class="label" for="set-connections">Connections per download</label><input id="set-connections" class="field" type="number" min="1" max="32" required bind:value={form.defaultConnections} aria-invalid={invalid('set-connections')} />
          <p class="hint mt-1">{connectionsPerDownloadHint}</p>
        </div>
        <div class="sm:col-span-2">
          <label class="label" for="set-host">Connections per server, all downloads</label><input id="set-host" class="field" type="number" min="1" max="64" required bind:value={form.maxConnectionsPerHost} aria-invalid={invalid('set-host')} />
          <p class="hint mt-1">{connectionsPerServerHint}</p>
        </div>
        <div><label class="label" for="set-speed">Total speed limit, all downloads (KB/s)</label><input id="set-speed" class="field" type="number" min="1" max="10000000" placeholder="Unlimited" bind:value={form.speedKb} aria-invalid={invalid('set-speed')} /></div>
        <p class="hint sm:col-span-2">Leave the speed limit empty for unlimited.</p>
        <div class="sm:col-span-2">
          {@render section('Per-site limits')}
          <p class="hint mt-1">{perSiteLimitsHint} *.example.com covers its subdomains.</p>
          <div class="mt-2 grid gap-2">
            {#each form.profiles as row, i (row.key)}
              <div class="flex items-end gap-2">
                <div class="min-w-0 flex-1"><label class="label" for="profile-site-{row.key}">Site</label><input id="profile-site-{row.key}" class="field" aria-invalid={invalid(`profile-site-${row.key}`)} bind:value={row.pattern} placeholder="example.com or *.example.com" spellcheck="false" /></div>
                <div class="w-28"><label class="label" for="profile-max-{row.key}">Connections per download</label><input id="profile-max-{row.key}" class="field" type="number" min="1" max="32" aria-invalid={invalid(`profile-max-${row.key}`)} bind:value={row.max} /></div>
                <button class="btn-danger" type="button" aria-label="Remove this per-site limit" onclick={() => form?.profiles.splice(i, 1)}>Remove</button>
              </div>
            {:else}
              <p class="hint">No per-site limits yet.</p>
            {/each}
            <div><button id="profile-add" class="btn" type="button" onclick={() => form?.profiles.push({ key: nextRowKey(), pattern: '', max: null })}><Icon name="add" size={15} class="text-icon-info" /> Add per-site limit</button></div>
          </div>
        </div>
        <label class="flex items-center gap-2 text-[13px] sm:col-span-2 {pcOnly ? 'opacity-60' : ''}"><input type="checkbox" bind:checked={form.allowLocalNetwork} disabled={pcOnly} /> Allow downloads from addresses on the local network</label>
        {#if pcOnly}<p class="hint flex items-start gap-1.5 sm:col-span-2"><Icon name="lock" size={13} class="mt-0.5 shrink-0" /> {pcOnlyNote}</p>{/if}
      </div>
    {:else if page === 'proxy'}
      <h1 class="mb-3 text-[18px] font-semibold">Proxy</h1>
      {#if pcOnly}<p class="card mb-3 flex max-w-xl items-start gap-2 bg-highlight p-3 text-[13px]"><Icon name="lock" size={15} class="mt-0.5 shrink-0" /> {pcOnlyNote}</p>{/if}
      <fieldset class="contents" disabled={pcOnly}>
      <div class="grid max-w-xl gap-3 sm:grid-cols-2">
        <fieldset class="sm:col-span-2">
          <legend class="label">Connection</legend>
          <div class="grid gap-1.5">
            <label class="inline-flex items-center gap-2 text-[13px]"><input type="radio" bind:group={form.proxy.mode} value="none" /> No proxy</label>
            <label class="inline-flex items-center gap-2 text-[13px]"><input type="radio" bind:group={form.proxy.mode} value="system" /> Use the system's proxy settings</label>
            <label class="inline-flex items-center gap-2 text-[13px]"><input type="radio" bind:group={form.proxy.mode} value="manual" /> Use this proxy server:</label>
          </div>
        </fieldset>
        <div class="grid gap-3 sm:col-span-2 sm:grid-cols-[150px_minmax(0,1fr)] {manualProxy ? '' : 'opacity-50'}">
          <div>
            <label class="label" for="proxy-type">Type</label>
            <select id="proxy-type" class="field" bind:value={form.proxy.type} disabled={!manualProxy}>
              {#each proxyTypes as name, i (name)}<option value={i}>{name}</option>{/each}
            </select>
          </div>
          <div><label class="label" for="proxy-address">Address (host:port)</label><input id="proxy-address" class="field font-mono" aria-invalid={invalid('proxy-address')} bind:value={form.proxy.host} disabled={!manualProxy} placeholder="proxy.example.com:8080" spellcheck="false" /></div>
        </div>
        <div class="sm:col-span-2 {manualProxy ? '' : 'opacity-50'}"><label class="label" for="proxy-user">User name (optional; SOCKS4/4a send it as the user ID)</label><input id="proxy-user" class="field" bind:value={form.proxy.username} disabled={!manualProxy} autocomplete="off" /></div>
        <div class="sm:col-span-2 {manualProxy && !form.proxy.forget ? '' : 'opacity-50'}">
          <label class="label" for="proxy-pass">{form.proxy.hasPassword ? 'Password (saved - leave empty to keep it)' : 'Password (optional)'}</label>
          <input id="proxy-pass" class="field" type="password" bind:value={form.proxy.password} disabled={!manualProxy || form.proxy.forget} autocomplete="new-password" />
        </div>
        {#if form.proxy.hasPassword}
          <label class="flex items-center gap-2 text-[13px] sm:col-span-2 {manualProxy ? '' : 'opacity-50'}"><input type="checkbox" bind:checked={form.proxy.forget} disabled={!manualProxy} /> Forget the saved proxy password</label>
        {/if}
      </div>
      </fieldset>
    {:else if page === 'logins'}
      <h1 class="mb-3 text-[18px] font-semibold">Site logins</h1>
      <p class="hint mb-3 max-w-xl">Credentials are sealed on the server and used for matching downloads. Re-enter the password when changing a saved site's address or user name. A login without http:// is sent over https only. Write *.example.com to include its subdomains.</p>
      {#if pcOnly}<p class="card mb-3 flex max-w-xl items-start gap-2 bg-highlight p-3 text-[13px]"><Icon name="lock" size={15} class="mt-0.5 shrink-0" /> {pcOnlyNote}</p>{/if}
      <fieldset class="contents" disabled={pcOnly}>
      <div class="grid max-w-xl gap-3">
        {#each form.logins as row, i (row.id)}
          <div class="card grid gap-3 p-3 sm:grid-cols-2 {row.removed ? 'opacity-55' : ''}">
            <div class="sm:col-span-2"><label class="label" for="login-site-{row.id}">Site or URL prefix</label><input id="login-site-{row.id}" class="field" aria-invalid={invalid(`login-site-${row.id}`)} bind:value={row.site} placeholder="https://example.com/private/ or example.com" disabled={row.removed} spellcheck="false" /></div>
            <div><label class="label" for="login-user-{row.id}">User name</label><input id="login-user-{row.id}" class="field" aria-invalid={invalid(`login-user-${row.id}`)} bind:value={row.username} autocomplete="off" disabled={row.removed} /></div>
            <div><label class="label" for="login-pass-{row.id}">{row.hasPassword ? 'Password (saved; leave empty to keep)' : 'Password'}</label><input id="login-pass-{row.id}" class="field" type="password" aria-invalid={invalid(`login-pass-${row.id}`)} bind:value={row.password} autocomplete="new-password" disabled={row.removed} /></div>
            <div class="flex justify-end sm:col-span-2"><button class="btn-danger" type="button" onclick={() => removeLogin(i)}>{row.removed ? 'Undo removal' : 'Remove'}</button></div>
          </div>
        {:else}
          <p class="hint">No site logins.</p>
        {/each}
        <div><button class="btn" type="button" onclick={addLogin}><Icon name="add" size={15} class="text-icon-info" /> Add site login</button></div>
      </div>
      </fieldset>
    {:else if page === 'torrents'}
      <h1 class="mb-3 text-[18px] font-semibold">Torrents</h1>
      <div class="grid max-w-xl gap-3">
        <div>
          <label class="flex items-center gap-2 text-[13px] font-semibold {pcOnly ? 'opacity-60' : ''}"><input type="checkbox" bind:checked={form.torrentsEnabled} disabled={pcOnly} /> Download torrents on {hostWord}</label>
          {#if pcOnly}<p class="hint mt-1 flex items-start gap-1.5"><Icon name="lock" size={13} class="mt-0.5 shrink-0" /> {pcOnlyNote}</p>{/if}
          <p class="hint mt-1">Adds Add magnet and Import torrent file, and a Torrents view. The torrent engine runs only while a torrent is downloading; with nothing to do it is closed and nothing listens on the network.</p>
        </div>
        <fieldset class="grid gap-3 pl-6 {form.torrentsEnabled ? '' : 'opacity-60'}" disabled={!form.torrentsEnabled}>
          {#if torrentAccount}
            <div role="radiogroup" aria-label="Magnets and .torrent files go to">
              <p class="label">Magnets and .torrent files go to</p>
              {#each [['thisPc', pcOnly ? 'This PC' : 'This server'], ['provider', providerNameOf(torrentAccount)]] as [value, label] (value)}
                <label class="flex items-center gap-2 text-[13px]"><input type="radio" name="torrent-route" value={value} bind:group={form.torrentRoute} /> {label}</label>
              {/each}
            </div>
          {/if}
          <div>
            <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={form.torrentChooseFiles} /> Ask which files to download before starting</label>
            <p class="hint mt-1">For a torrent with several files. A magnet asks once its file list arrives.</p>
          </div>
        </fieldset>
        {#if form.seeding}
          {@render section('Seeding')}
          <fieldset class="grid gap-3 {form.torrentsEnabled ? '' : 'opacity-60'}" disabled={!form.torrentsEnabled}>
            <div>
              <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={form.seeding.afterDownload} /> Keep seeding after the download finishes</label>
              <p class="hint mt-1">Other peers can then download its pieces from {hostWord}. Start seeding and Stop seeding in a torrent's menu do it for one torrent.</p>
            </div>
            <div class="grid gap-3 sm:grid-cols-2">
              <div><label class="label" for="seed-ratio">Stop seeding at ratio</label><input id="seed-ratio" class="field" type="number" min="0" max="100" step="0.1" required bind:value={form.seeding.ratio} aria-invalid={invalid('seed-ratio')} /></div>
              <div><label class="label" for="seed-hours">Stop seeding after (hours)</label><input id="seed-hours" class="field" type="number" min="0" max="8760" step="1" required bind:value={form.seeding.hours} aria-invalid={invalid('seed-hours')} /></div>
            </div>
            <p class="hint">Seeding stops at whichever comes first. 0 is no limit, but not both.</p>
            <div class="max-w-xs"><label class="label" for="seed-upload">Upload limit for torrents (KB/s)</label><input id="seed-upload" class="field" type="number" min="0" max="10000000" placeholder="None of its own" bind:value={form.seeding.uploadKb} aria-invalid={invalid('seed-upload')} /></div>
            <p class="hint">Empty: torrents upload at most at the total speed limit in Options › Connection, or without a limit when there is none.</p>
          </fieldset>
        {/if}
        {#if form.peers}
          {@render section('Finding peers and privacy')}
          <fieldset class="grid gap-2 {form.torrentsEnabled && !pcOnly ? '' : 'opacity-60'}" disabled={!form.torrentsEnabled || pcOnly}>
            {#if pcOnly}<p class="hint flex items-start gap-1.5"><Icon name="lock" size={13} class="mt-0.5 shrink-0" /> {pcOnlyNote}</p>{/if}
            <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={form.peers.dht} /> DHT (find peers without a tracker)</label>
            <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={form.peers.pex} /> Peer exchange (PEX)</label>
            <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={form.peers.lsd} /> Local peers on this network (LSD)</label>
            <p class="hint">All three are always off for private torrents.</p>
            <div class="max-w-xs">
              <label class="label" for="tor-encryption">Encryption</label>
              <select id="tor-encryption" class="field" bind:value={form.peers.encryption}>
                {#each torrentEncryptions as [value, label] (value)}<option {value}>{label}</option>{/each}
              </select>
            </div>
            <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={form.peers.useProxy} /> Use the proxy from Options › Proxy for peers and trackers</label>
            <p class="hint">It needs a proxy typed in Options › Proxy: HTTP or SOCKS5, not the system proxy. With HTTP, DHT, local peers and uTP are off while this is on.</p>
          </fieldset>
          {@render section('Connections')}
          <fieldset class="grid gap-3 {form.torrentsEnabled ? '' : 'opacity-60'}" disabled={!form.torrentsEnabled}>
            <div class="grid gap-3 sm:grid-cols-3">
              <div><label class="label" for="tor-seeds">Torrents seeding at once</label><input id="tor-seeds" class="field" type="number" min="0" max="1000" step="1" placeholder="All" bind:value={form.peers.seedsAtOnce} aria-invalid={invalid('tor-seeds')} /></div>
              <div><label class="label" for="tor-per">Connections per torrent</label><input id="tor-per" class="field" type="number" min="0" max="2000" step="1" placeholder="No limit of its own" bind:value={form.peers.perTorrent} aria-invalid={invalid('tor-per')} /></div>
              <div><label class="label" for="tor-total">Connections in all</label><input id="tor-total" class="field" type="number" min="0" max="20000" step="1" placeholder="The engine's default" bind:value={form.peers.total} aria-invalid={invalid('tor-total')} /></div>
            </div>
            <p class="hint">Empty or 0: every finished torrent seeds, a torrent has no connection limit of its own, and the torrent engine's own total applies. The others wait their turn to seed.</p>
          </fieldset>
        {/if}
        {@render section('Network')}
        <dl class="grid grid-cols-[minmax(120px,auto)_1fr] gap-x-4 gap-y-1.5 text-[13px]">
          {#each portLines as line (line.label)}
            <dt class="text-muted">{line.label}</dt><dd class="min-w-0 break-words {line.problem ? 'text-error' : ''}">{line.value}</dd>
          {/each}
        </dl>
        <p class="hint flex items-start gap-1.5"><Icon name="lock" size={13} class="mt-0.5 shrink-0" /> {pcOnly ? 'The port, router forwarding and firewall are set in the app on the PC.' : 'The port and router forwarding are set where the server starts: DOWNLOADMANAGER_TORRENT_PORT (6881 unless set) and DOWNLOADMANAGER_TORRENT_UPNP. Publish the port, TCP and UDP.'}</p>
        {#if networkProblem}<p class="hint text-error">Couldn't read the port status. {networkProblem}</p>{/if}
        {#if !form.peers}<p class="hint">Torrents connect directly: the proxy in Options › Proxy is not used for them.</p>{/if}
      </div>
    {:else if page === 'updates'}
      <h1 class="mb-3 text-[18px] font-semibold">Updates</h1>
      <div class="card mb-3 max-w-xl bg-highlight p-3 text-[13px]">
        <p class="flex items-start gap-2"><Icon name="lock" size={16} class="mt-0.5 shrink-0" />
          {store.texts.updatesNote}</p>
      </div>
      <dl class="grid max-w-xl grid-cols-[minmax(150px,auto)_1fr] gap-x-4 gap-y-2 text-[13px]">
        <dt class="text-muted">Shut down or sleep when done</dt><dd>{store.model.settings?.allowSystemCompletionActions ? 'Allowed' : 'Not allowed'}</dd>
      </dl>
    {:else if page === 'extraction'}
      <h1 class="mb-3 text-[18px] font-semibold">Extraction</h1>
      {#if archiveState === 'failed'}
        <p class="tone-failed mb-2 text-[13px]" role="alert">Couldn't read the extraction settings. {archiveError}</p>
        <button class="btn" type="button" disabled={archiveBusy} onclick={() => void loadArchive()}>{archiveBusy ? 'Reading the extraction settings...' : 'Try again'}</button>
      {:else if archiveForm}
        <div class="grid max-w-xl gap-3">
          {@render section('When a download finishes')}
          <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={archiveForm.autoExtract} /> Extract archives automatically after they finish downloading</label>
          <p class="hint">Applies to archives that finish after this is turned on. A multi-part archive waits for all its parts. Any finished archive can also be extracted by hand.</p>
          {@render section('Extractor')}
          <p class="hint">Inbound extracts with 7-Zip, which comes with it: RAR, 7z, zip and the other formats 7-Zip reads, with passwords and multi-part sets. 7-Zip is free software under the GNU LGPL, from www.7-zip.org.</p>
          {#if tool}<p class="text-[13px] {tool.found ? 'tone-done' : 'tone-failed'}">{tool.message}</p>{/if}
          {@render section('Where files go')}
          <fieldset>
            <legend class="label">Extract to</legend>
            <div class="grid gap-1.5">
              {#each archiveDestinationLabels as label, i (label)}
                <label class="inline-flex items-center gap-2 text-[13px]"><input type="radio" bind:group={archiveForm.destination} value={i} /> {label}</label>
              {/each}
            </div>
          </fieldset>
          <div class="pl-7"><FolderField id="archive-folder" label="Extraction folder" bind:value={archiveForm.folder} disabled={archiveForm.destination !== 2} /></div>
          <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={archiveForm.preserveFolders} /> Keep the folders stored in the archive</label>
          <p class="hint">Turned off, every file goes straight into the destination.</p>
          <fieldset>
            <legend class="label">If a file with the same name is already there</legend>
            <div class="grid gap-1.5">
              {#each archiveConflictLabels as label, i (label)}
                <label class="inline-flex items-center gap-2 text-[13px]"><input type="radio" bind:group={archiveForm.conflict} value={i} /> {label}</label>
              {/each}
            </div>
          </fieldset>
          {@render section('Archive files')}
          <fieldset>
            <legend class="label">After a successful extraction</legend>
            <div class="grid gap-1.5">
              <label class="inline-flex items-center gap-2 text-[13px]"><input type="radio" bind:group={archiveForm.deleteArchives} value={false} /> Keep the archive files</label>
              <label class="inline-flex items-center gap-2 text-[13px]"><input type="radio" bind:group={archiveForm.deleteArchives} value={true} /> Delete the archive files</label>
            </div>
          </fieldset>
          <p class="hint">Archives are deleted only after the extraction has succeeded and its files have passed verification. If it fails or is cancelled, they are kept.</p>
        </div>
      {:else}
        <p class="text-muted">Reading the extraction settings…</p>
      {/if}
    {:else if page.startsWith('provider:')}
      {@const account = store.model.accounts.find((candidate) => `provider:${candidate.provider}` === page)}
      {#if account}<ProviderAccount {account} />{:else}<p class="text-[13px] text-muted">This provider is not on the server any more.</p>{/if}
    {:else if page === 'signin'}
      <h1 class="mb-3 text-[18px] font-semibold">Sign-in</h1>
      {#if !store.signInRequired}
        <p class="card mb-4 bg-highlight p-3 text-[13px]">{store.texts.authOffNote}</p>
      {:else if passwordFromEnvironment}
        <p class="mb-4 text-[13px] text-muted">{store.texts.passwordSourceNote}</p>
      {:else}
        <form class="card mb-6 grid max-w-xl gap-3 p-3 sm:grid-cols-2" onsubmit={(event) => { event.preventDefault(); void changePassword(); }}>
          <div class="sm:col-span-2">
            <h2 class="text-[14px] font-semibold">Change password</h2>
            <p class="hint">This happens as soon as you select Change password, without OK or Apply.</p>
          </div>
          <div class="sm:col-span-2"><label class="label" for="pw-current">Current password</label><input id="pw-current" class="field" type="password" bind:value={current} autocomplete="current-password" /></div>
          <div><label class="label" for="pw-new">New password (8 characters or more)</label><input id="pw-new" class="field" type="password" bind:value={next} autocomplete="new-password" minlength="8" /></div>
          <div><label class="label" for="pw-repeat">The same password again</label><input id="pw-repeat" class="field" type="password" bind:value={repeat} autocomplete="new-password" aria-invalid={repeat && repeat !== next ? 'true' : undefined} />
            {#if repeat && repeat !== next}<p class="mt-1 text-[12px] text-error">The two passwords aren't the same.</p>{/if}</div>
          <label class="flex items-start gap-2 text-[13px] sm:col-span-2"><input type="checkbox" class="mt-0.5" bind:checked={keepPaired} />
            <span>Keep the paired browser extensions<span class="hint block">Otherwise they are removed and pair again, in case someone who knew the old password paired one. Desktop apps are always removed and pair again with the new password.</span></span></label>
          <div class="sm:col-span-2"><button class="btn-primary" type="submit" disabled={!current || next.length < 8 || repeat !== next}>Change password</button>
            <span class="hint ml-2">Other browsers are signed out.</span></div>
        </form>
      {/if}

      <h2 class="mb-2 text-[15px] font-semibold">Paired apps</h2>
      <p class="hint mb-3">A browser extension can send downloads here and stop, resume or delete them. It can't see your settings or logins. A desktop app can do everything a signed-in browser can, settings and logins included. Remove any you don't know.</p>
      {#if pairing}
        <div class="card mb-3 p-4 text-center">
          <p class="mb-1 text-[13px]">In the extension's Options, choose this server and enter:</p>
          <p class="my-2 font-mono text-[28px] font-semibold tracking-[0.25em]" aria-label="Pairing code">{pairing.code.slice(0, 4)}&thinsp;{pairing.code.slice(4)}</p>
          <p class="hint">Works once, for {Math.floor(pairLeft / 60)}:{String(pairLeft % 60).padStart(2, '0')} more.</p>
          <button class="btn mt-2" disabled={pairingBusy} onclick={finishPairing}>Done</button>
        </div>
      {:else}
        <button class="btn mb-3" disabled={pairingBusy} onclick={pair}><Icon name="plug" size={15} class="text-icon-info" /> Pair a browser</button>
        <!-- UI.R41: no extension yet? Where to get it, before pairing. -->
        <details class="mb-3 max-w-xl text-[13px]">
          <summary class="cursor-pointer text-muted">Don't have the extension yet?</summary>
          <div class="mt-2"><ExtensionLinks hostKind={store.model.hello?.hostKind} /></div>
        </details>
      {/if}
      <ul class="card divide-y divide-divider">
        {#each tokens as token (token.id)}
          <li class="flex flex-wrap items-center gap-2 px-3 py-2 text-[13px]">
            <span class="min-w-0 flex-1"><span class="block truncate font-semibold">{token.name}</span>
              <span class="block text-[12px] text-muted">{token.role && roleNames[token.role] ? `${roleNames[token.role]} · ` : ''}Paired {dateTime(token.createdAt)}{token.lastUsedAt ? ` · last used ${dateTime(token.lastUsedAt)}` : ' · not used yet'}</span></span>
            <button class="btn-danger" onclick={() => (removingToken = token)}>Remove</button>
          </li>
        {:else}
          <li class="px-3 py-6 text-center text-[13px] text-muted">No app is paired.</li>
        {/each}
      </ul>

      {#if store.signInRequired}
        <button class="btn mt-6" onclick={() => store.signOut()}><Icon name="logout" size={15} /> Sign out</button>
      {/if}
    {/if}
  </section>
</div>

<footer class="sticky bottom-0 z-10 flex flex-wrap items-center gap-2 border-t border-divider bg-chrome px-4 py-2.5">
  <div class="min-w-0 flex-1 basis-full text-[13px] sm:basis-0">
    {#if message}<p class="tone-failed" role="alert">{message}</p>{:else if dirty}<p class="text-muted" role="status">You have changes that are not saved.</p>{/if}
  </div>
  <button class="btn-primary min-w-20" type="button" disabled={saving} onclick={() => void ok()}>OK</button>
  <button class="btn min-w-20" type="button" disabled={saving} onclick={cancel}>Cancel</button>
  <button class="btn min-w-20" type="button" disabled={saving} onclick={() => void save()}>Apply</button>
</footer>
</div>

{#if removingToken}
  {@const token = removingToken}
  <Confirm
    title="Remove {token.name}?"
    message="{token.name} ({kindOf(token)}) will lose access to {hostWord} at once. {token.role === 'remoteClient' ? 'To use it again, pair the desktop app with the password.' : 'To use it again, pair it with a new code.'}"
    primary="Remove"
    danger
    onconfirm={() => revoke(token)}
    onclose={() => (removingToken = null)}
  />
{/if}

{#if leaveTo}
  {@const to = leaveTo}
  <Dialog title="Unsaved changes" onclose={() => (leaveTo = null)}>
    <p class="text-[13px]">Leave Options without saving your changes?</p>
    {#snippet footer()}
      <button class="btn-primary" type="button" onclick={() => (leaveTo = null)}>Stay</button>
      <button class="btn" type="button" onclick={() => go(to)}>Leave without saving</button>
    {/snippet}
  </Dialog>
{/if}

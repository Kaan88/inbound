<script lang="ts">
  import { copyText } from '../lib/clipboard';
  import { untrack } from 'svelte';
  import AskDialog from '../components/AskDialog.svelte';
  import Dialog from '../components/Dialog.svelte';
  import ProgressBar from '../components/ProgressBar.svelte';
  import SegmentMap from '../components/SegmentMap.svelte';
  import SegmentTable from '../components/SegmentTable.svelte';
  import TorrentFilesPanel from '../components/TorrentFilesPanel.svelte';
  import TorrentOptionsPanel from '../components/TorrentOptionsPanel.svelte';
  import TorrentOverview from '../components/TorrentOverview.svelte';
  import TorrentSwarmPanel from '../components/TorrentSwarmPanel.svelte';
  import { canStartSeeding, canStopSeeding, hasTorrentControls, mayRun, seedGoalText, seedSaid, torrentTabs } from '../lib/torrentDetails';
  import { knownListenPort, saveToText, seedGoalLine } from '../lib/torrentList';
  import { announceSaid, canAnnounce, canRecheck, recheckRepairs, recheckSaid } from '../lib/torrentControls';
  import { cantTell, routeOf } from '../lib/addlines';
  import {
    addressLabel, barValue, completedSize, detailRows, failureLabel, failureText, hasOwnAddress, heading, mergeSegments, noFileText, noticeText,
    hideAddresses, pollsSegments, redownloadRefusal, segmentRows, segmentsMove, updateRates, shownAddress, speedLimitFrom, speedLimitHelp, speedLimitText, speedLimitUnavailable, splitPath,
  } from '../lib/details';
  import { archiveRowView, extractSummary, fullWithNote, looksLikeArchive, planFor, type ArchivePasswordTarget } from '../lib/archives';
  import { dateTime, percent, speed, tone } from '../lib/format';
  import { store } from '../lib/store.svelte';
  import { everyWhileVisible } from '../lib/ticker';
  import type { ArchiveSet, ClassifyResult, ConnectionInfo, Job, Segment } from '../lib/types';
  import MoveRename from './MoveRename.svelte';
  import Properties from './Properties.svelte';
  import RefreshAddress from './RefreshAddress.svelte';

  // start: 'redownload' when the row menu's Redownload opened this, so its questions show here (U-WU-10). startTab: the
  // tab to open on (T3: the row menu's Set limits… opens a torrent's Options).
  let { jobId, set, start, startTab, onclose, onpassword }: {
    jobId: string; set?: ArchiveSet; start?: 'redownload'; startTab?: 'options' | 'files'; onclose: () => void; onpassword: (target: ArchivePasswordTarget) => void;
  } = $props();

  // The download as the server has it. When it leaves the list the dialog stays, saying so, until it is closed (D21).
  let last = $state<Job | null>(untrack(() => store.model.jobs[jobId] ?? null));
  const live = $derived(store.model.jobs[jobId]);
  $effect(() => {
    if (live) last = live;
  });
  const removed = $derived(!live);
  const job = $derived(live ?? last);

  const connected = $derived(store.connection === 'open');
  const complete = $derived(job?.state === 'completed');
  // The completion window belongs to the desktop app on the PC. A browser session gets the tray name but never openUi.
  const desktopApp = $derived(store.features.openUi);
  const providerName = $derived(store.model.accounts.find((a) => a.provider === job?.remoteProvider)?.providerName ?? job?.remoteProvider ?? 'your provider');
  const archive = $derived(set ? archiveRowView(set) : null);
  // What the archive commands would take for this one file (ArchiveRules.Plan).
  const plan = $derived(job ? planFor([{ jobId: job.id, fileName: job.fileName, filePath: job.finalFilePath, set }], [], null, connected) : null);
  async function extractThis() {
    if (!job) return;
    const result = await store.attempt<{ sets?: ArchiveSet[]; ignored?: { reason?: string }[] }>('archive.extract', { jobIds: [job.id] });
    if (result) store.toast(extractSummary(result));
  }

  // Opening a download is a click, which is when a browser lets the page ask for system notices.
  store.askForNotices();

  type Tab = 'status' | 'files' | 'peers' | 'trackers' | 'pieces' | 'options' | 'speed' | 'completion';
  // T1: a torrent waiting for its files opens on them (DownloadWindow); T3: Set limits… opens its Options.
  let tab = $state<Tab>(untrack(() => (startTab && store.model.jobs[jobId]?.torrent ? startTab : store.model.jobs[jobId]?.torrent?.awaitingFileChoice ? 'files' : 'status')));
  const isTorrent = $derived(!!job?.torrent);
  // T3: Overview facts, Options, Force recheck and Announce now only where the server has them (an older one keeps T2's tabs).
  const controls = $derived(hasTorrentControls(job));
  // T2: a torrent has Files, Peers, Trackers and Pieces & Speed, finished or not (it may be seeding).
  const tabs = $derived<[Tab, string][]>(isTorrent
    ? (torrentTabs(job?.state === 'completed', controls) as [Tab, string][])
    : [['status', 'Download status'], ['speed', 'Speed limiter'], ['completion', 'Options on completion']]);
  // A tab that went away (the torrent finished while its speed limiter was open) falls back to the status.
  $effect(() => {
    if (!tabs.some(([key]) => key === tab)) tab = 'status';
  });
  const showTabs = $derived(!!job && !removed && (!complete || isTorrent));
  // WEB-T8: the goal from Options › Torrents, or that a finished torrent isn't shared at all.
  const seedGoal = $derived(seedGoalLine(store.model.settings, job?.torrent?.seeding === true, seedGoalText(store.model.settings?.torrentSeedRatio, store.model.settings?.torrentSeedHours)));
  // The Docker server's real port isn't in its settings (DOWNLOADMANAGER_TORRENT_PORT), so only the Windows app shows one.
  const listenPort = $derived(knownListenPort(store.model.settings, store.model.hello?.hostKind));

  async function seed(on: boolean) {
    if (await run('torrent.seed', { on })) store.toast(seedSaid(on, 1));
  }

  // T3: check the files on disk again, or ask the trackers for peers now. The Host says why when it can't.
  async function recheck() {
    const running = !!job && mayRun(job);
    const repairs = !!job && recheckRepairs(job);
    if (await run('torrent.recheck')) store.toast(recheckSaid(running, repairs));
  }

  async function announce() {
    if (await run('torrent.announce')) store.toast(announceSaid);
  }
  let notice = $state('');
  let working = $state(false);
  let dialog = $state<'cancel' | 'delete' | 'move' | 'properties' | 'refresh' | null>(null);
  let question = $state<{ text: string; primary: string; secondary?: string; onprimary: () => void; onsecondary?: () => void } | null>(null);

  // ---- Segments (D2) ----
  let segments = $state<Segment[]>([]);
  let connections = $state<ConnectionInfo[]>([]);
  let segmentProblem = $state('');
  const highWater = new Map<number, number>();
  const rates = new Map<number, number>();
  let loadingSegments = false;

  async function loadSegments() {
    const current = job;
    if (loadingSegments || !connected || removed || !current || !pollsSegments(current)) return;
    loadingSegments = true;
    try {
      const saved = await store.ask<Segment[]>('job.segments', { jobId });
      const live = await store.ask<ConnectionInfo[]>('job.connections', { jobId });
      segmentProblem = '';
      connections = Array.isArray(live) ? live : [];
      const merged = mergeSegments(Array.isArray(saved) ? saved : [], connections, job ?? current, highWater);
      // The speed smoothing moves once per sample, here, and not whenever the table is drawn.
      updateRates(merged, connections, rates);
      segments = merged;
    } catch (error) {
      segmentProblem = `Saved segment details unavailable: ${error instanceof Error ? error.message : String(error)}`;
    } finally {
      loadingSegments = false;
    }
  }

  // Read once when the dialog opens; again each second only while the download transfers and this tab shows (audit 4
  // M11). `moving` changes with the state, not with each progress event, so the timer is not made again for those.
  const moving = $derived(!!job && segmentsMove(job));
  $effect(() => {
    // Again when the connection comes back, or the download stops or starts moving.
    void connected;
    void moving;
    untrack(() => void loadSegments());
  });
  $effect(() => {
    if (!moving) return;
    return everyWhileVisible(1000, () => void loadSegments());
  });

  // A download that ended has no live segments left to show.
  $effect(() => {
    if (job && !pollsSegments(job) && segments.length && !complete) {
      segments = [];
      connections = [];
    }
  });

  const segmentView = $derived(segmentRows(segments, connections, rates));

  // ---- Speed limiter (D1) ----
  let useLimit = $state(false);
  let limitText = $state('');
  let shownLimit: number | null | undefined = undefined;
  let limitNotice = $state('');
  $effect(() => {
    const value = job?.speedLimitBytesPerSecond ?? null;
    if (shownLimit !== value) {
      shownLimit = value;
      useLimit = !!value && value > 0;
      limitText = speedLimitText(value);
    }
  });
  const canLimit = $derived(!!job?.canChangeSpeedLimit);
  // The notice is rewritten whenever the limiter becomes available or unavailable (DownloadWindow).
  $effect(() => {
    void canLimit;
    limitNotice = '';
  });
  const limiterNotice = $derived(limitNotice || (canLimit ? speedLimitHelp : speedLimitUnavailable));

  async function applyLimit() {
    if (!canLimit) {
      limitNotice = 'Speed limiting is unavailable for this transfer.';
      return;
    }
    const parsed = speedLimitFrom(useLimit, limitText);
    if (!parsed.ok) {
      limitNotice = parsed.error;
      return;
    }
    working = true;
    try {
      await store.ask('job.update', { jobId, speedLimitBytesPerSecond: parsed.bytesPerSecond });
      limitNotice = parsed.bytesPerSecond === 0 ? 'Speed limiter is off for this download.' : 'Speed limit applied to this download.';
    } catch (error) {
      limitNotice = error instanceof Error ? error.message : String(error);
    } finally {
      working = false;
    }
  }

  // ---- Completion options (D9) ----
  const globalShow = $derived(store.model.settings?.showCompletionDialog !== false);
  const showForJob = $derived(job?.showCompletionDialog ?? globalShow);

  async function setShowForJob(value: boolean) {
    try {
      await store.ask('job.update', { jobId, showCompletionDialog: value });
    } catch (error) {
      notice = error instanceof Error ? error.message : String(error);
    }
  }

  async function setDontShowAgain(checked: boolean) {
    const ok = await store.saveSettings((settings) => { settings.showCompletionDialog = !checked; }, '');
    if (ok) notice = checked ? 'The default completion window is disabled. Individual download choices still apply.' : 'Completion windows will continue to appear.';
  }

  // ---- Actions ----
  async function run(type: string, payload: Record<string, unknown> = {}): Promise<boolean> {
    working = true;
    notice = '';
    try {
      await store.ask(type, { jobId, ...payload });
      return true;
    } catch (error) {
      notice = error instanceof Error ? error.message : String(error);
      return false;
    } finally {
      working = false;
    }
  }

  async function cancelDownload() {
    dialog = null;
    if (job?.canCancel) await run('job.cancel', { deleteFile: true, onlyIfUnfinished: true });
  }

  async function deleteDownload() {
    dialog = null;
    if (await run('job.remove', { deleteFile: !job?.fileRemovedAfterExtraction })) onclose();
  }

  function nothingToDelete(): string {
    return 'Its archive was removed after extraction, so no file is deleted.';
  }

  const isWebLink = (value: string) => /^https?:\/\//i.test(value);

  async function redownload() {
    const current = job;
    if (!current) return;
    notice = '';
    const refusal = redownloadRefusal(current);
    if (refusal) {
      notice = refusal;
      return;
    }
    // Only a web link can be a provider's. The job may be a direct choice made on purpose, so that stays on offer.
    if (isWebLink(current.url) && store.has('remote')) {
      working = true;
      try {
        const result = await store.ask<ClassifyResult>('remote.classify', { text: current.url });
        const name = result.providerName || providerName;
        const route = routeOf({ input: current.url, position: 1, result, error: null, direct: false });
        if (route === 'provider') {
          question = {
            text: `${name} handles this site, so this link can go through your account. It can also download directly from the site instead.`,
            primary: `Add through ${name}`,
            secondary: 'Download directly',
            onprimary: () => void addThroughProvider(current),
            onsecondary: () => void addDirect(current),
          };
          return;
        }
        if (cantTell({ input: current.url, position: 1, result, error: null, direct: false }) || result.checkIncomplete) {
          question = {
            text: result.note
              ? `${result.note} Download it directly only if you know it isn't one of those sites.`
              : "This app couldn't tell what this address is. Try the check again, or download directly.",
            primary: 'Try again',
            secondary: 'Download directly',
            onprimary: () => void redownload(),
            onsecondary: () => void addDirect(current),
          };
          return;
        }
      } catch (error) {
        notice = error instanceof Error ? error.message : String(error);
        return;
      } finally {
        working = false;
      }
    }
    await addDirect(current);
  }

  let started = false;
  $effect(() => {
    if (started || start !== 'redownload' || !job) return;
    started = true;
    void redownload();
  });

  async function addDirect(current: Job) {
    question = null;
    working = true;
    try {
      const result = await store.ask<{ accepted: boolean; error?: string }>('job.add', {
        url: current.url, destinationDirectory: current.destinationDirectory, fileName: current.fileName, categoryId: current.categoryId,
        // The Host reads 'web' as an app add and marks it as added from another device (it opens no window there).
        conflictPolicy: 'rename', rememberDestination: false, source: 'web',
      });
      if (!result.accepted) notice = result.error ?? 'The server rejected the redownload.';
      else store.toast('The download was added again.');
    } catch (error) {
      notice = error instanceof Error ? error.message : String(error);
    } finally {
      working = false;
    }
  }

  async function addThroughProvider(current: Job) {
    question = null;
    working = true;
    try {
      await store.ask('remote.add', { input: current.url, destination: current.destinationDirectory });
      store.toast(`The link was sent through ${providerName}.`);
    } catch (error) {
      notice = error instanceof Error ? error.message : String(error);
    } finally {
      working = false;
    }
  }

  async function copy(text: string, done: string) {
    if (await copyText(text)) store.toast(done);
    else notice = 'The browser did not allow copying. Select the text and copy it by hand.';
  }

  const rows = $derived(job ? detailRows(job) : []);
  const bar = $derived(job ? barValue(job) : 0);
  const title = $derived(removed || !job ? 'Download removed' : (complete ? `Download complete — ${job.fileName || 'Download'}` : `${(percent(job) ?? 0).toFixed(1)}% — ${job.fileName || 'Download'}`));
  const noticeLine = $derived(removed ? 'This download is no longer in the list.' : notice || (job ? hideAddresses(noticeText(job)) : ''));
  const failLabel = $derived(job ? failureLabel(job) : null);
  const ownAddress = $derived(!!job && hasOwnAddress(job));
  const folderOf = $derived(job ? splitPath(job.finalFilePath).directory : '');
</script>

{#snippet finished(job: Job)}
  <div class="grid gap-2 text-[13px]">
    <div>{completedSize(job)}</div>
    {#if ownAddress}
      <label class="mt-1.5 font-semibold" for="done-address">{addressLabel(job)}</label>
      <input id="done-address" class="field font-mono" readonly value={shownAddress(job)} onfocus={(event) => event.currentTarget.select()} />
    {:else}
      <div><span class="text-muted">Source</span> <span class="ml-2">{providerName}</span></div>
    {/if}
    <label class="font-semibold" for="done-path">The file saved as</label>
    <input id="done-path" class="field font-mono" readonly value={job.finalFilePath} onfocus={(event) => event.currentTarget.select()} />
    {#if job.fileRemovedAfterExtraction}<p class="hint">{noFileText(hideAddresses(job.statusNote))}</p>{/if}
    {#if job.torrent}
      <!-- A finished torrent keeps its summary here; its files and peers are in the other tabs. -->
      <dl class="mt-1 grid grid-cols-[minmax(110px,auto)_1fr] gap-x-4 gap-y-1.5">
        {#each rows.filter((row) => ['Status', 'Peers', 'Uploaded', 'Seeding', 'Files', 'Info hash'].includes(row.label)) as row (row.label)}
          <dt class="text-muted">{row.label}</dt><dd class="tabular break-all">{row.value}</dd>
        {/each}
        <dt class="text-muted">Save to</dt><dd class="break-all">{saveToText(job)}</dd>
        {#if !controls}<dt class="text-muted">Seeding goal</dt><dd>{seedGoal} (Options › Torrents)</dd>{/if}
        {#if listenPort > 0}<dt class="text-muted">Listen port</dt><dd class="tabular">{listenPort}</dd>{/if}
      </dl>
      {#if controls}<TorrentOverview {job} />{/if}
    {/if}
    {#if set}
      <div><span class="text-muted">Extraction</span> <span class="tone-{archive?.tone} ml-2" title={archive?.tooltip}>{archive?.text || fullWithNote(set)}</span></div>
    {/if}
    {#if desktopApp}
      <label class="mt-2 flex items-center gap-2"><input type="checkbox" checked={showForJob} disabled={!connected} onchange={(event) => void setShowForJob(event.currentTarget.checked)} /> Show the completion window for this download</label>
      <label class="flex items-center gap-2"><input type="checkbox" checked={!globalShow} disabled={!connected} onchange={(event) => void setDontShowAgain(event.currentTarget.checked)} /> Don't show this dialog again</label>
    {/if}
  </div>
{/snippet}

<Dialog {title} {onclose} wide>
  <div class="mb-3 text-[15px] font-semibold">{removed ? 'Download removed' : job ? heading(job) : ''}</div>

  {#if job && !removed}
    <div class="mb-3 truncate text-[13px] font-semibold" title={job.fileName}>{job.fileName || 'Download'}</div>
  {/if}

  {#if showTabs && job}
    <div role="tablist" aria-label="Download details" class="mb-3 flex gap-1 overflow-x-auto border-b border-divider">
      {#each tabs as [key, label] (key)}
        <button
          role="tab"
          class="-mb-px shrink-0 whitespace-nowrap border-b-2 px-3 py-1.5 text-[13px] {tab === key ? 'border-accent font-semibold' : 'border-transparent text-muted hover:text-text'}"
          aria-selected={tab === key}
          onclick={() => (tab = key as Tab)}
        >{label}</button>
      {/each}
    </div>

    {#if tab === 'status' && complete}
      {@render finished(job)}
    {:else if tab === 'status'}
      <div class="grid gap-2">
        {#if ownAddress}
          <div class="text-[13px] font-semibold">{addressLabel(job)}</div>
          <div class="min-w-0 select-text break-all font-mono text-[12px]">{shownAddress(job)}</div>
        {:else}
          <div class="text-[13px]"><span class="text-muted">Source</span> <span class="ml-2">{providerName}</span></div>
        {/if}
      </div>

      <dl class="mt-3 grid grid-cols-[minmax(110px,auto)_1fr] gap-x-4 gap-y-1.5 text-[13px]">
        {#each rows as row (row.label)}
          <dt class="text-muted">{row.label}</dt><dd class="tabular">{row.value}</dd>
        {/each}
        {#if job.requestedConnections}
          <dt class="text-muted">Connections</dt>
          <dd class="tabular">{job.activeConnections ?? 0} of {job.requestedConnections}{job.waitingForHost ? `, waiting for ${job.waitingForHost}` : ''}</dd>
        {/if}
        <dt class="text-muted">Queue</dt><dd>{job.queueName ?? job.queueId}</dd>
        <dt class="text-muted">Added</dt><dd>{dateTime(job.createdAt)}</dd>
        {#if job.torrent}
          <dt class="text-muted">Save to</dt><dd class="break-all">{saveToText(job)}</dd>
          {#if !controls}<dt class="text-muted">Seeding goal</dt><dd>{seedGoal} (Options › Torrents)</dd>{/if}
          {#if listenPort > 0}<dt class="text-muted">Listen port</dt><dd class="tabular">{listenPort}</dd>{/if}
        {/if}
        {#if hideAddresses(job.statusNote)}<dt class="text-muted">Note</dt><dd>{hideAddresses(job.statusNote)}</dd>{/if}
        {#if failLabel && job.failure}<dt class="text-muted">{failLabel}</dt><dd class="text-error">{failureText(job)}</dd>{/if}
        {#if set}
          <dt class="text-muted">Extraction</dt>
          <dd>
            <span class="tone-{archive?.tone}" title={archive?.tooltip}>{archive?.text}</span>
            <span class="block text-[12px] text-muted">{fullWithNote(set)}</span>
          </dd>
        {/if}
      </dl>

      {#if !isTorrent}<SegmentTable rows={segmentView} problem={segmentProblem} />{/if}
      {#if isTorrent && controls}<div class="mt-3"><TorrentOverview {job} /></div>{/if}
    {:else if tab === 'files' && job.torrent}
      <TorrentFilesPanel {job} />
    {:else if tab === 'options' && job.torrent && controls}
      <TorrentOptionsPanel {job} />
    {:else if (tab === 'peers' || tab === 'trackers' || tab === 'pieces') && job.torrent}
      <!-- One panel per tab, so a tab never shows another tab's replies or waits for another tab's timer. -->
      {#key tab}<TorrentSwarmPanel {job} kind={tab} />{/key}
    {:else if tab === 'speed'}
      <div class="grid gap-3">
        <div class="text-[13px]">Current transfer rate: <span class="tabular inline-block min-w-20 text-right" aria-label="Current transfer rate">{speed(job.bytesPerSecond) || '—'}</span></div>
        <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" bind:checked={useLimit} disabled={!canLimit} /> Use speed limiter</label>
        <div>
          <label class="label" for="limit-input">Maximum download speed (KB/s)</label>
          <input id="limit-input" class="field" inputmode="decimal" bind:value={limitText} disabled={!canLimit || !useLimit} placeholder="Enter a positive number" autocomplete="off" />
        </div>
        <p class="hint" role="status">{limiterNotice}</p>
        <div><button class="btn" disabled={!connected || !canLimit || working} onclick={applyLimit}>Apply speed limit</button></div>
      </div>
    {:else}
      <div class="grid gap-3">
        <div class="text-[13px] font-semibold">Save to</div>
        <div class="select-text break-all text-[13px]">{job.finalFilePath}</div>
        {#if desktopApp}
          <label class="flex items-center gap-2 text-[13px]"><input type="checkbox" checked={showForJob} disabled={!connected} onchange={(event) => void setShowForJob(event.currentTarget.checked)} /> Show the completion window for this download</label>
          <p class="hint">The global completion preference can be changed from the completion window.</p>
        {/if}
      </div>
    {/if}

    {#if !complete}
    <div class="mt-4">
      {#if segments.length > 0 && job.totalBytes}
        <SegmentMap {segments} total={job.totalBytes} />
      {:else if bar === null}
        <ProgressBar value={null} height={14} />
      {:else}
        <ProgressBar value={bar} height={14} />
      {/if}
    </div>
    {/if}
  {:else if job && !removed}
    {@render finished(job)}
  {/if}


  <p class="mt-3 min-h-5 text-[12.5px] {notice || (job?.failure && !removed) ? 'text-error' : 'text-muted'}" role="status">{noticeLine}</p>

  {#snippet footer()}
    {#if job && !removed}
      <button class="btn" disabled={!connected || !job.canPause || working} onclick={() => run('job.pause')}>Stop</button>
      <button class="btn" disabled={!connected || !job.canResume || working} onclick={() => run('job.resume')}>Resume</button>
      {#if canStartSeeding(job)}<button class="btn" disabled={!connected || working} onclick={() => void seed(true)}>Start seeding</button>{/if}
      {#if canStopSeeding(job)}<button class="btn" disabled={!connected || working} onclick={() => void seed(false)}>Stop seeding</button>{/if}
      {#if job.torrent && controls}
        <button class="btn" disabled={!connected || working || !canRecheck(job)} title="Check the files on disk again. A finished torrent that doesn't seed is repaired: its damaged pieces download again." onclick={() => void recheck()}>Force recheck</button>
        <button class="btn" disabled={!connected || working || !canAnnounce(job)} title="Ask the trackers for peers now" onclick={() => void announce()}>Announce now</button>
      {/if}
      {#if job.canCancel}<button class="btn" disabled={!connected || working} onclick={() => (dialog = 'cancel')}>Cancel</button>{/if}
      <button class="btn" disabled={!connected || working} title="Delete this download and its file" onclick={() => (dialog = 'delete')}>Delete</button>
      {#if !removed}
        <!-- T1: a torrent has no single address or file to redownload, move or rename. -->
        {#if !job.torrent}<button class="btn" disabled={!connected || working} onclick={() => void redownload()}>Redownload</button>{/if}
        {#if complete && !job.fileRemovedAfterExtraction}
          {#if !job.torrent}<button class="btn" disabled={!connected || working} onclick={() => (dialog = 'move')}>Move/Rename…</button>{/if}
          <button class="btn" onclick={() => copy(job.finalFilePath, 'The path was copied.')}>Copy path</button>
          <button class="btn" onclick={() => copy(folderOf, 'The folder path was copied.')}>Copy folder path</button>
        {/if}
        <!-- A finished download keeps its file: only the address Redownload uses changes. -->
        {#if !job.isRemote && !job.url.toLowerCase().startsWith('remote://') && !job.torrent}
          <button class="btn" disabled={!connected || working} onclick={() => (dialog = 'refresh')}>Refresh download address…</button>
        {/if}
        <button class="btn" disabled={!connected} onclick={() => (dialog = 'properties')}>Properties…</button>
        {#if plan?.password}<button class="btn" onclick={() => onpassword(plan!.password!)}>Archive password…</button>{/if}
        {#if plan && (plan.canExtract || set !== undefined || looksLikeArchive(job.fileName))}
          <button class="btn" disabled={!plan.canExtract} title={plan.extractText} onclick={extractThis}>{plan.extractText}</button>
        {/if}
      {/if}
    {/if}
    <button class="btn" onclick={onclose}>{job?.isTerminal || removed ? 'Close' : 'Hide'}</button>
  {/snippet}
</Dialog>

{#if dialog === 'cancel'}
  <AskDialog title="Cancel download?" text="Cancel this transfer and delete its partial file?" confirm="Cancel download" keep="Keep downloading" onconfirm={cancelDownload} onclose={() => (dialog = null)} />
{:else if dialog === 'delete' && job}
  <AskDialog
    title="Delete download?"
    text={job.fileRemovedAfterExtraction
      ? `Delete ${job.fileName ? `“${job.fileName}”` : 'this download'} from the list? ${nothingToDelete()}`
      : `Delete ${job.fileName ? `“${job.fileName}”` : 'this download'} and its downloaded file? This cannot be undone.`}
    confirm="Delete"
    danger
    onconfirm={deleteDownload}
    onclose={() => (dialog = null)}
  />
{:else if dialog === 'move' && job}
  <MoveRename {job} onclose={() => (dialog = null)} />
{:else if dialog === 'properties' && job}
  <Properties {job} onclose={() => (dialog = null)} />
{:else if dialog === 'refresh' && job}
  <RefreshAddress {job} onclose={() => (dialog = null)} />
{/if}

{#if question}
  <Dialog title="Redownload" onclose={() => (question = null)}>
    <p class="text-[13px]">{question.text}</p>
    {#snippet footer()}
      <button class="btn" onclick={() => (question = null)}>Cancel</button>
      {#if question?.secondary}<button class="btn" onclick={() => { const q = question; question = null; q?.onsecondary?.(); }}>{question.secondary}</button>{/if}
      <button class="btn-primary" onclick={() => { const q = question; question = null; q?.onprimary(); }}>{question?.primary}</button>
    {/snippet}
  </Dialog>
{/if}

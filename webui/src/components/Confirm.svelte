<script lang="ts">
  import Dialog from './Dialog.svelte';

  // The action comes first, but Enter initially cancels.
  let { title, message, primary, danger = false, busy = false, onconfirm, onclose }: {
    title: string;
    message: string;
    primary: string;
    danger?: boolean;
    busy?: boolean;
    onconfirm: () => void;
    onclose: () => void;
  } = $props();
</script>

<Dialog {title} {onclose}>
  <p class="text-[13px]">{message}</p>
  {#snippet footer()}
    <button class={danger ? 'btn-danger' : 'btn-primary'} disabled={busy} onclick={onconfirm}>{primary}</button>
    <button class="btn" data-autofocus onclick={onclose}>Cancel</button>
  {/snippet}
</Dialog>

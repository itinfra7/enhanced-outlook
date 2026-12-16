<script lang="ts">
  // 발신자 얼굴 크게 보기 모달: 좌클릭(얼굴·바깥 모두) 닫기, 우클릭(다운로드·닫기) 컨텍스트 메뉴.
  import { api, errorText } from './api';
  import { avatarColor, avatarEpoch, avatarInitials, avatarModal, closeAvatarModal } from './avatarState.svelte';

  interface Props {
    ontoast?: (msg: string) => void;
  }

  let { ontoast }: Props = $props();

  let target = $derived(avatarModal.current);
  let failed = $state(false);
  let loaded = $state(false);
  let menu = $state<{ x: number; y: number } | null>(null);

  let src = $derived(
    target ? `http://app-avatar.localhost/HR480x480/${encodeURIComponent(target.email)}?v=${avatarEpoch.v}` : '',
  );

  $effect(() => {
    void src;
    failed = false;
    loaded = false;
    menu = null;
  });

  function close() {
    menu = null;
    closeAvatarModal();
  }

  function onBackdropClick(e: MouseEvent) {
    if (e.button !== 0) return;
    if (menu) {
      menu = null;
      return;
    }
    close();
  }

  function onContext(e: MouseEvent) {
    e.preventDefault();
    e.stopPropagation();
    menu = { x: e.clientX, y: e.clientY };
  }

  async function download(e: MouseEvent) {
    e.stopPropagation();
    const t = target;
    menu = null;
    if (!t) return;
    try {
      const path = await api.saveSenderPhoto(t.email, t.name);
      if (path) ontoast?.(`사진을 저장했습니다: ${path}`);
    } catch (err) {
      ontoast?.(errorText(err));
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (target && e.key === 'Escape') {
      e.preventDefault();
      close();
    }
  }
</script>

<svelte:window {onkeydown} />

{#if target}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div class="avatar-backdrop" role="presentation" onclick={onBackdropClick} oncontextmenu={onContext}>
    <div class="card">
      <div
        class="photo"
        style:background={loaded && !failed ? '#111' : avatarColor(target.email.toLowerCase() || target.name)}
      >
        {#if !loaded || failed}
          <span class="init">{avatarInitials(target.name, target.email)}</span>
        {/if}
        {#if src && !failed}
          <img
            {src}
            alt={target.name || target.email}
            class:ready={loaded}
            onload={(e) => {
              const img = e.currentTarget as HTMLImageElement;
              if (img.naturalWidth <= 1 || img.naturalHeight <= 1) {
                failed = true;
                loaded = false;
              } else {
                loaded = true;
              }
            }}
            onerror={() => {
              failed = true;
              loaded = false;
            }}
          />
        {/if}
      </div>
      <div class="caption">
        {#if target.name}<div class="name">{target.name}</div>{/if}
        <div class="email">{target.email}</div>
      </div>
    </div>

    {#if menu}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <div
        class="ctx"
        role="menu"
        tabindex="-1"
        style:left="{menu.x}px"
        style:top="{menu.y}px"
        onclick={(e) => e.stopPropagation()}
        oncontextmenu={(e) => e.preventDefault()}
      >
        <button role="menuitem" disabled={failed || !loaded} onclick={download}>다운로드</button>
        <button role="menuitem" onclick={() => close()}>닫기</button>
      </div>
    {/if}
  </div>
{/if}

<style>
  .avatar-backdrop {
    position: fixed;
    inset: 0;
    z-index: 200;
    display: flex;
    align-items: center;
    justify-content: center;
    background: rgba(0, 0, 0, 0.55);
  }

  .card {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    padding: 20px;
    border-radius: 12px;
    background: var(--bg);
    box-shadow: 0 12px 36px rgba(0, 0, 0, 0.35);
    cursor: pointer;
  }

  .photo {
    position: relative;
    width: 280px;
    height: 280px;
    border-radius: 50%;
    overflow: hidden;
    display: flex;
    align-items: center;
    justify-content: center;
    color: #fff;
    font-size: 92px;
    font-weight: 600;
    user-select: none;
  }

  .photo img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
  }

  .photo img.ready {
    opacity: 1;
  }

  .caption {
    text-align: center;
  }

  .name {
    font-size: 15px;
    font-weight: 600;
    color: var(--fg);
  }

  .email {
    font-size: 12.5px;
    color: var(--fg-muted);
    margin-top: 2px;
  }

  .ctx {
    position: fixed;
    z-index: 210;
    min-width: 120px;
    padding: 4px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.25);
    display: flex;
    flex-direction: column;
  }

  .ctx button {
    padding: 6px 12px;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: var(--fg);
    font: inherit;
    font-size: 13px;
    text-align: left;
    cursor: pointer;
  }

  .ctx button:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .ctx button:disabled {
    color: var(--fg-muted);
    cursor: default;
  }
</style>

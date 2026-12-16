<script lang="ts">
  // Outlook 발신자 얼굴(프로필 사진, 없으면 웹메일과 동일한 이니셜 원형 배지).
  import { avatarColor, avatarEpoch, avatarInitials, openAvatarModal } from './avatarState.svelte';

  interface Props {
    email: string;
    name?: string;
    size?: number;
  }

  let { email, name = '', size = 28 }: Props = $props();

  let failed = $state(false);
  let loaded = $state(false);

  let cleanEmail = $derived(email.trim());
  let src = $derived(
    cleanEmail ? `http://app-avatar.localhost/HR64x64/${encodeURIComponent(cleanEmail)}?v=${avatarEpoch.v}` : '',
  );
  let initials = $derived(avatarInitials(name, cleanEmail));
  let bg = $derived(avatarColor(cleanEmail.toLowerCase() || name));

  $effect(() => {
    void src;
    failed = false;
    loaded = false;
  });

  function onclick(e: MouseEvent) {
    e.stopPropagation();
    openAvatarModal(cleanEmail, name);
  }

  function ondblclick(e: MouseEvent) {
    e.stopPropagation();
  }
</script>

<button
  type="button"
  class="avatar"
  style:width="{size}px"
  style:height="{size}px"
  style:font-size="{Math.round(size * 0.38)}px"
  style:background={loaded && !failed ? 'transparent' : bg}
  title={name ? `${name} (${cleanEmail})` : cleanEmail}
  aria-label="{name || cleanEmail} 프로필 사진 크게 보기"
  {onclick}
  {ondblclick}
>
  {#if !loaded || failed}
    <span class="init" aria-hidden="true">{initials}</span>
  {/if}
  {#if src && !failed}
    <img
      {src}
      alt=""
      class:ready={loaded}
      decoding="async"
      loading="lazy"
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
</button>

<style>
  .avatar {
    position: relative;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 0;
    border: 0;
    border-radius: 50%;
    overflow: hidden;
    color: #fff;
    font-weight: 600;
    letter-spacing: -0.02em;
    cursor: pointer;
    user-select: none;
  }

  .avatar:hover {
    filter: brightness(0.95);
    box-shadow: 0 0 0 2px var(--accent);
  }

  .init {
    line-height: 1;
  }

  img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
  }

  img.ready {
    opacity: 1;
  }
</style>

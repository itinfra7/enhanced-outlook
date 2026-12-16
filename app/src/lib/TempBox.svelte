<script lang="ts">
  // 임시 파일함: 파일·폴더를 7z(대용량 시 분할) 압축해 서버 '임시 파일함' 폴더에 보관(최대 500 MB, 7일 후 자동 삭제).
  import { onMount } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { api, errorText } from './api';
  import { bytes, fullDate } from './format';
  import type { TempBoxView, TempFileView, TempProgress } from './types';

  interface Props {
    online: boolean;
    onlogin: () => void;
    ontoast: (msg: string) => void;
  }

  let { online, onlogin, ontoast }: Props = $props();

  let box = $state<TempBoxView>({
    files: [],
    usedBytes: 0,
    maxBytes: 500 * 1024 * 1024,
    online: false,
  });
  let loading = $state(false);
  let busy = $state(false);
  let dropping = $state(false);
  let error = $state('');
  let progress = $state<TempProgress | null>(null);

  let usedPct = $derived(box.maxBytes > 0 ? Math.min(100, (box.usedBytes / box.maxBytes) * 100) : 0);

  function remainText(expiresAt: number): string {
    const diff = expiresAt - Date.now();
    if (diff <= 0) return '만료됨(곧 자동 삭제)';
    const hours = Math.floor(diff / 3_600_000);
    const days = Math.floor(hours / 24);
    const remH = hours % 24;
    if (days > 0) return `${days}일 ${remH}시간 남음`;
    const mins = Math.max(1, Math.floor((diff % 3_600_000) / 60_000));
    return hours > 0 ? `${hours}시간 ${mins}분 남음` : `${mins}분 남음`;
  }

  export async function reload() {
    loading = true;
    error = '';
    try {
      box = await api.tempboxList();
    } catch (e) {
      error = errorText(e);
    } finally {
      loading = false;
    }
  }

  async function uploadPaths(paths: string[]) {
    if (!paths.length || busy) return;
    if (!online) {
      ontoast('Outlook에 로그인하면 파일을 올릴 수 있습니다');
      return;
    }
    busy = true;
    error = '';
    progress = { kind: 'upload', name: '', step: '준비 중…', done: 0, total: 1 };
    try {
      box = await api.tempboxUpload(paths);
      ontoast(`${paths.length}개 항목을 임시 파일함에 올렸습니다`);
    } catch (e) {
      error = errorText(e);
      ontoast(error);
    } finally {
      busy = false;
      progress = null;
    }
  }

  async function pick(folder: boolean) {
    try {
      const paths = await api.tempboxPick(folder);
      if (paths.length) await uploadPaths(paths);
    } catch (e) {
      ontoast(errorText(e));
    }
  }

  async function download(f: TempFileView) {
    if (busy) return;
    busy = true;
    error = '';
    progress = { kind: 'download', name: f.name, step: '다운로드 준비 중…', done: 0, total: f.partsTotal };
    try {
      const saved = await api.tempboxDownload(f.id);
      if (saved) ontoast(`저장했습니다: ${saved}`);
    } catch (e) {
      error = errorText(e);
      ontoast(error);
    } finally {
      busy = false;
      progress = null;
    }
  }

  async function remove(f: TempFileView) {
    if (busy) return;
    if (!window.confirm(`'${f.name}'을(를) 임시 파일함에서 완전 삭제할까요?`)) return;
    busy = true;
    error = '';
    try {
      box = await api.tempboxDelete(f.id);
      ontoast(`삭제했습니다: ${f.name}`);
    } catch (e) {
      error = errorText(e);
      ontoast(error);
    } finally {
      busy = false;
    }
  }

  $effect(() => {
    if (online) void reload();
  });

  onMount(() => {
    void reload();
    const un = [
      listen<TempProgress>('tempbox-progress', (e) => {
        progress = e.payload;
      }),
      getCurrentWebview().onDragDropEvent((e) => {
        if (e.payload.type === 'over' || e.payload.type === 'enter') dropping = true;
        else if (e.payload.type === 'leave') dropping = false;
        else if (e.payload.type === 'drop') {
          dropping = false;
          void uploadPaths(e.payload.paths);
        }
      }),
    ];
    return () => {
      for (const u of un) void u.then((f) => f());
    };
  });
</script>

<section class="tempbox" class:dropping aria-label="임시 파일함">
  <header class="bar">
    <span class="title">📦 임시 파일함</span>
    <span class="quota" title="최대 500 MB · 업로드 후 7일 지나면 자동 완전 삭제">
      <span class="qbar"><span class="qfill" class:warn={usedPct >= 80} class:full={usedPct >= 95} style:width="{usedPct}%"></span></span>
      <span class="qtext">{bytes(box.usedBytes)} / {bytes(box.maxBytes)}</span>
    </span>
    <div class="btns">
      <button class="tbtn primary" disabled={!online || busy} onclick={() => void pick(false)}>파일 올리기</button>
      <button class="tbtn" disabled={!online || busy} onclick={() => void pick(true)}>폴더 올리기</button>
      <button class="tbtn" disabled={loading || busy} onclick={() => void reload()}>
        {loading ? '불러오는 중…' : '새로고침'}
      </button>
    </div>
  </header>

  <div class="hint">
    파일이나 폴더를 여기로 끌어다 놓으면 7z(대용량 시 분할)로 압축해 서버에 보관하며, 다른 PC에서도 다운로드할 수 있습니다. 올린 항목은 <b>7일 후 서버·로컬에서 자동 완전 삭제</b>됩니다.
  </div>

  {#if progress}
    <div class="prog">
      <div class="prog-text">
        <span>{progress.name ? `${progress.name} · ` : ''}{progress.step}</span>
        {#if progress.total > 0}
          <span>{Math.round((progress.done / progress.total) * 100)}%</span>
        {/if}
      </div>
      <div class="prog-bar">
        <div
          class="prog-fill"
          style:width="{progress.total > 0 ? Math.min(100, (progress.done / progress.total) * 100) : 100}%"
        ></div>
      </div>
    </div>
  {/if}

  {#if error}
    <div class="err">{error}</div>
  {/if}

  {#if !online}
    <div class="empty">
      <p>Outlook에 로그인하면 임시 파일함의 파일을 올리거나 다운로드할 수 있습니다.</p>
      <button class="tbtn primary" onclick={onlogin}>Outlook 로그인</button>
    </div>
  {:else if loading && box.files.length === 0}
    <div class="empty">임시 파일함을 불러오는 중…</div>
  {:else if box.files.length === 0}
    <div class="empty dropbox">
      <p class="big">보관된 임시 파일이 없습니다</p>
      <p>파일이나 폴더를 이 화면으로 끌어다 놓거나 위 버튼으로 올려 보세요.</p>
    </div>
  {:else}
    <div class="list">
      {#each box.files as f (f.id)}
        <div class="row" class:incomplete={!f.complete}>
          <span class="ico" aria-hidden="true">{f.isDir ? '📁' : '📄'}</span>
          <div class="meta">
            <div class="name" title={f.name}>
              {f.name}
              {#if f.partsTotal > 1}
                <span class="badge">{f.partsTotal}개 분할</span>
              {/if}
              {#if !f.complete}
                <span class="badge warn">미완성 ({f.partsHave}/{f.partsTotal})</span>
              {/if}
            </div>
            <div class="sub">
              <span>원본 {bytes(f.origSize)} · 압축 {bytes(f.compSize)}</span>
              <span>·</span>
              <span>올림 {fullDate(f.uploadedAt)}</span>
              <span>·</span>
              <span class="exp">{remainText(f.expiresAt)}</span>
            </div>
          </div>
          <div class="row-actions">
            <button class="tbtn" disabled={busy || !f.complete} onclick={() => void download(f)}>다운로드</button>
            <button class="tbtn danger" disabled={busy} onclick={() => void remove(f)}>삭제</button>
          </div>
        </div>
      {/each}
    </div>
  {/if}

  {#if dropping}
    <div class="drop-overlay">
      <div>여기에 놓으면 7z로 압축해 임시 파일함에 올립니다</div>
    </div>
  {/if}
</section>

<style>
  .tempbox {
    position: relative;
    grid-column: 2 / 4;
    grid-row: 2;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--bg);
  }

  .bar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 12px;
    height: 40px;
    padding: 0 14px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-pane);
  }

  .title {
    font-weight: 600;
    font-size: 14px;
  }

  .quota {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: var(--fg-muted);
  }

  .qbar {
    display: inline-block;
    width: 110px;
    height: 7px;
    border-radius: 4px;
    background: var(--border);
    overflow: hidden;
  }

  .qfill {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  .qfill.warn {
    background: #d87a00;
  }

  .qfill.full {
    background: #c50f1f;
  }

  .btns {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-left: auto;
  }

  .tbtn {
    height: 26px;
    padding: 0 11px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg);
    color: var(--fg);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }

  .tbtn:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .tbtn:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .tbtn.primary {
    border-color: var(--accent);
    background: var(--accent);
    color: #fff;
  }

  .tbtn.primary:hover:not(:disabled) {
    filter: brightness(0.94);
  }

  .tbtn.danger {
    color: #c50f1f;
  }

  .hint {
    flex: none;
    padding: 8px 14px;
    font-size: 12px;
    color: var(--fg-muted);
    background: var(--bg-pane);
    border-bottom: 1px solid var(--border-soft);
  }

  .prog {
    flex: none;
    padding: 8px 14px;
    background: #e8f3fc;
    border-bottom: 1px solid #c3ddf5;
    font-size: 12.5px;
  }

  .prog-text {
    display: flex;
    justify-content: space-between;
    margin-bottom: 4px;
  }

  .prog-bar {
    height: 6px;
    border-radius: 3px;
    background: #cde3f7;
    overflow: hidden;
  }

  .prog-fill {
    height: 100%;
    background: var(--accent);
    transition: width 0.15s ease;
  }

  .err {
    flex: none;
    padding: 8px 14px;
    background: #fde7e9;
    color: #a4262c;
    font-size: 12.5px;
    border-bottom: 1px solid #f1bbbc;
  }

  .empty {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 24px;
    color: var(--fg-muted);
    text-align: center;
  }

  .dropbox {
    margin: 24px;
    border: 2px dashed var(--border);
    border-radius: 10px;
  }

  .big {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    color: var(--fg);
  }

  .list {
    flex: 1;
    overflow: auto;
    padding: 8px 14px;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--border-soft);
  }

  .row:hover {
    background: var(--bg-hover);
  }

  .row.incomplete {
    opacity: 0.72;
  }

  .ico {
    font-size: 20px;
    flex: none;
  }

  .meta {
    flex: 1;
    min-width: 0;
  }

  .name {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 13.5px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .badge {
    flex: none;
    padding: 1px 6px;
    border-radius: 10px;
    background: var(--bg-pane);
    border: 1px solid var(--border);
    font-size: 11px;
    font-weight: 500;
    color: var(--fg-muted);
  }

  .badge.warn {
    background: #fff4ce;
    border-color: #e6c665;
    color: #8a5300;
  }

  .sub {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 3px;
    font-size: 12px;
    color: var(--fg-muted);
  }

  .exp {
    color: var(--accent-text);
  }

  .row-actions {
    flex: none;
    display: flex;
    gap: 6px;
  }

  .drop-overlay {
    position: absolute;
    inset: 8px;
    z-index: 30;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 2px dashed var(--accent);
    border-radius: 10px;
    background: rgb(0 120 212 / 0.12);
    color: var(--accent-text);
    font-size: 16px;
    font-weight: 600;
    pointer-events: none;
  }
</style>

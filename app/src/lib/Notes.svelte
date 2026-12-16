<script lang="ts">
  // 메모장(1.5.0): 네이버 메모장 스타일 좌측 목록 + 우측 순수 텍스트 편집기(서버 '메모장 - EO' 폴더와 동기화).
  import { onDestroy, onMount } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import { api, errorText } from './api';
  import { fullDate, listDate } from './format';
  import type { NoteView } from './types';

  interface Props {
    online: boolean;
    ontoast: (msg: string) => void;
  }

  let { online, ontoast }: Props = $props();

  const COLORS = [
    { id: 'yellow', label: '노랑', bg: '#fff9db', border: '#f5d76e', dot: '#f5c542' },
    { id: 'green', label: '초록', bg: '#ebfbee', border: '#8ce99a', dot: '#51cf66' },
    { id: 'blue', label: '파랑', bg: '#e7f5ff', border: '#74c0fc', dot: '#339af0' },
    { id: 'pink', label: '분홍', bg: '#fff0f6', border: '#faa2c1', dot: '#f06595' },
    { id: 'purple', label: '보라', bg: '#f3f0ff', border: '#b197fc', dot: '#845ef7' },
    { id: 'gray', label: '회색', bg: '#f8f9fa', border: '#ced4da', dot: '#868e96' },
  ] as const;

  function colorOf(id: string) {
    return COLORS.find((c) => c.id === id) ?? COLORS[0];
  }

  let notes = $state<NoteView[]>([]);
  let currentId = $state<string | null>(null);
  let search = $state('');
  let colorFilter = $state<string>('');
  let syncing = $state(false);
  let saveState = $state<'saved' | 'saving' | 'dirty'>('saved');

  // 편집 중인 현재 메모 필드
  let editTitle = $state('');
  let editBody = $state('');
  let editColor = $state('yellow');
  let editPinned = $state(false);
  let hasUnsaved = false;
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  let today = new Date();

  let current = $derived(notes.find((n) => n.id === currentId) ?? null);
  let filtered = $derived.by(() => {
    const q = search.trim().toLowerCase();
    return notes.filter((n) => {
      if (colorFilter && n.color !== colorFilter) return false;
      if (!q) return true;
      return n.title.toLowerCase().includes(q) || n.body.toLowerCase().includes(q);
    });
  });

  function displayTitle(n: NoteView): string {
    if (n.title.trim()) return n.title.trim();
    const first = n.body
      .split('\n')
      .map((l) => l.trim())
      .find(Boolean);
    return first ? first.slice(0, 60) : '(제목 없음)';
  }

  function previewOf(n: NoteView): string {
    const lines = n.body
      .split('\n')
      .map((l) => l.trim())
      .filter(Boolean);
    if (!n.title.trim() && lines.length > 0) lines.shift();
    return lines.join(' ').slice(0, 100) || '내용 없음';
  }

  function loadIntoEditor(n: NoteView | null) {
    clearTimeout(saveTimer);
    hasUnsaved = false;
    if (!n) {
      editTitle = '';
      editBody = '';
      editColor = 'yellow';
      editPinned = false;
      saveState = 'saved';
      return;
    }
    editTitle = n.title;
    editBody = n.body;
    editColor = n.color;
    editPinned = n.pinned;
    saveState = n.dirty ? 'dirty' : 'saved';
  }

  async function flushCurrent(sync = true) {
    clearTimeout(saveTimer);
    if (!currentId || !hasUnsaved) return;
    const id = currentId;
    const t = editTitle;
    const b = editBody;
    const c = editColor;
    const p = editPinned;
    hasUnsaved = false;
    saveState = 'saving';
    try {
      const saved = await api.noteSave(id, t, b, c, p, sync);
      upsertLocal(saved);
      if (currentId === id && !hasUnsaved) saveState = 'saved';
    } catch (e) {
      hasUnsaved = true;
      saveState = 'dirty';
      ontoast(`메모 저장 실패: ${errorText(e)}`);
    }
  }

  function upsertLocal(n: NoteView) {
    const idx = notes.findIndex((x) => x.id === n.id);
    if (idx >= 0) notes[idx] = n;
    else notes.unshift(n);
    notes = [...notes].sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.updatedAt - a.updatedAt);
  }

  function scheduleSave() {
    hasUnsaved = true;
    saveState = 'dirty';
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => void flushCurrent(true), 1500);
  }

  async function selectNote(id: string) {
    if (id === currentId) return;
    await flushCurrent(true);
    currentId = id;
    loadIntoEditor(notes.find((n) => n.id === id) ?? null);
  }

  async function createNote() {
    await flushCurrent(true);
    try {
      const created = await api.noteCreate(colorFilter || 'yellow');
      upsertLocal(created);
      currentId = created.id;
      loadIntoEditor(created);
    } catch (e) {
      ontoast(errorText(e));
    }
  }

  async function togglePin() {
    if (!currentId) return;
    editPinned = !editPinned;
    hasUnsaved = true;
    await flushCurrent(true);
  }

  async function pickColor(c: string) {
    if (!currentId || editColor === c) return;
    editColor = c;
    hasUnsaved = true;
    await flushCurrent(true);
  }

  async function copyNote() {
    if (!current) return;
    const text = editTitle.trim() ? `${editTitle.trim()}\n\n${editBody}` : editBody;
    try {
      await navigator.clipboard.writeText(text);
      ontoast('메모 내용을 복사했습니다');
    } catch {
      ontoast('복사하지 못했습니다');
    }
  }

  async function removeNote() {
    if (!current) return;
    const name = displayTitle(current);
    if (!window.confirm(`'${name}' 메모를 완전 삭제할까요?`)) return;
    const id = current.id;
    clearTimeout(saveTimer);
    hasUnsaved = false;
    try {
      await api.noteDelete(id);
      notes = notes.filter((n) => n.id !== id);
      const next = filtered[0] ?? notes[0] ?? null;
      currentId = next?.id ?? null;
      loadIntoEditor(next);
      ontoast('메모를 삭제했습니다');
    } catch (e) {
      ontoast(errorText(e));
    }
  }

  async function loadLocal() {
    try {
      const list = await api.notesList();
      notes = list;
      if (currentId && !list.some((n) => n.id === currentId)) {
        currentId = list[0]?.id ?? null;
        loadIntoEditor(list[0] ?? null);
      } else if (!currentId && list.length > 0) {
        currentId = list[0].id;
        loadIntoEditor(list[0]);
      } else if (currentId && !hasUnsaved) {
        loadIntoEditor(list.find((n) => n.id === currentId) ?? null);
      }
    } catch (e) {
      ontoast(errorText(e));
    }
  }

  async function syncNow() {
    if (!online || syncing) return;
    await flushCurrent(false);
    syncing = true;
    try {
      const list = await api.notesSync();
      notes = list;
      if (currentId && !hasUnsaved) {
        const found = list.find((n) => n.id === currentId) ?? null;
        if (found) loadIntoEditor(found);
        else {
          currentId = list[0]?.id ?? null;
          loadIntoEditor(list[0] ?? null);
        }
      } else if (!currentId && list.length > 0) {
        currentId = list[0].id;
        loadIntoEditor(list[0]);
      }
    } catch (e) {
      ontoast(`메모장 동기화 실패: ${errorText(e)}`);
    } finally {
      syncing = false;
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
      e.preventDefault();
      if (hasUnsaved) void flushCurrent(true);
      else if (online) void syncNow();
    }
  }

  onDestroy(() => {
    void flushCurrent(true);
  });

  onMount(() => {
    void loadLocal().then(() => {
      if (online) void syncNow();
    });
    const un = listen('notes-changed', () => {
      void loadLocal();
    });
    return () => {
      void un.then((f) => f());
    };
  });
</script>

<svelte:window {onkeydown} />

<section class="notes-shell" aria-label="메모장">
  <aside class="nlist">
    <div class="nhead">
      <button class="nbtn primary" onclick={() => void createNote()}>+ 새 메모</button>
      <button class="nbtn" disabled={!online || syncing} onclick={() => void syncNow()} title="서버와 동기화">
        {syncing ? '동기화…' : '새로고침'}
      </button>
    </div>
    <div class="nsearch">
      <input type="search" bind:value={search} placeholder="메모 검색" aria-label="메모 검색" />
    </div>
    <div class="nfilters">
      <button class="fdot all" class:on={colorFilter === ''} title="전체 색상" onclick={() => (colorFilter = '')}>전체</button>
      {#each COLORS as c (c.id)}
        <button
          class="fdot"
          class:on={colorFilter === c.id}
          style:background={c.dot}
          title={c.label}
          aria-label="{c.label} 필터"
          onclick={() => (colorFilter = colorFilter === c.id ? '' : c.id)}
        ></button>
      {/each}
    </div>
    <div class="ncards">
      {#each filtered as n (n.id)}
        {@const col = colorOf(n.color)}
        <button
          class="ncard"
          class:sel={n.id === currentId}
          style:border-left-color={col.dot}
          style:background={n.id === currentId ? col.bg : undefined}
          onclick={() => void selectNote(n.id)}
        >
          <div class="ntop">
            <span class="ntitle">{displayTitle(n)}</span>
            {#if n.pinned}<span class="npin" title="고정">📌</span>{/if}
          </div>
          <div class="nprev">{previewOf(n)}</div>
          <div class="ndate">
            <span>{listDate(n.updatedAt, today)}</span>
            {#if n.dirty}<span class="ndirty">· 미동기화</span>{/if}
          </div>
        </button>
      {:else}
        <p class="nempty">{search || colorFilter ? '조건에 맞는 메모가 없습니다' : '메모가 없습니다'}</p>
      {/each}
    </div>
  </aside>

  <main class="neditor" style:background={current ? colorOf(editColor).bg : 'var(--bg)'}>
    {#if current}
      <header class="ebar">
        <button class="nbtn" class:pinned={editPinned} title="상단 고정" onclick={() => void togglePin()}>
          📌 {editPinned ? '고정됨' : '고정'}
        </button>
        <div class="palette" role="radiogroup" aria-label="메모 색상">
          {#each COLORS as c (c.id)}
            <button
              class="pdot"
              class:on={editColor === c.id}
              style:background={c.dot}
              title={c.label}
              aria-label={c.label}
              onclick={() => void pickColor(c.id)}
            ></button>
          {/each}
        </div>
        <span class="estate">
          {#if saveState === 'saving'}저장 중…{:else if saveState === 'dirty'}수정됨{:else if online}서버 저장됨{:else}로컬 저장됨{/if}
          · {fullDate(current.updatedAt)}
        </span>
        <div class="eacts">
          <button class="nbtn" onclick={() => void copyNote()}>복사</button>
          <button class="nbtn danger" onclick={() => void removeNote()}>삭제</button>
        </div>
      </header>
      <input
        class="etitle"
        type="text"
        bind:value={editTitle}
        placeholder="제목"
        oninput={scheduleSave}
      />
      <textarea
        class="ebody"
        bind:value={editBody}
        placeholder="메모를 입력하세요… (입력 후 자동 저장 및 서버 동기화)"
        oninput={scheduleSave}
      ></textarea>
      <footer class="efoot">
        <span>{editBody.length.toLocaleString()}자</span>
        <span>Ctrl+S 즉시 저장</span>
      </footer>
    {:else}
      <div class="enone">
        <p>왼쪽에서 메모를 선택하거나 <b>+ 새 메모</b>를 눌러 작성하세요.</p>
        <button class="nbtn primary" onclick={() => void createNote()}>+ 새 메모 만들기</button>
      </div>
    {/if}
  </main>
</section>

<style>
  .notes-shell {
    grid-column: 2 / 4;
    grid-row: 2;
    display: grid;
    grid-template-columns: 280px 1fr;
    min-width: 0;
    min-height: 0;
    background: var(--bg);
  }

  .nlist {
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-right: 1px solid var(--border);
    background: var(--bg-pane);
  }

  .nhead {
    display: flex;
    gap: 6px;
    padding: 8px 10px;
    border-bottom: 1px solid var(--border-soft);
  }

  .nhead .primary {
    flex: 1;
  }

  .nsearch {
    padding: 6px 10px 4px;
  }

  .nsearch input {
    width: 100%;
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg);
    color: var(--fg);
    font: inherit;
    font-size: 12.5px;
    box-sizing: border-box;
  }

  .nfilters {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px 8px;
    border-bottom: 1px solid var(--border);
  }

  .fdot {
    width: 16px;
    height: 16px;
    padding: 0;
    border: 2px solid transparent;
    border-radius: 50%;
    cursor: pointer;
  }

  .fdot.all {
    width: auto;
    height: 20px;
    padding: 0 7px;
    border-radius: 10px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--fg-muted);
    font-size: 11px;
  }

  .fdot.on {
    border-color: var(--fg);
  }

  .fdot.all.on {
    border-color: var(--accent);
    color: var(--accent-text);
    font-weight: 600;
  }

  .ncards {
    flex: 1;
    overflow: auto;
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .ncard {
    display: flex;
    flex-direction: column;
    gap: 3px;
    width: 100%;
    padding: 8px 10px;
    border: 1px solid var(--border-soft);
    border-left: 4px solid #f5c542;
    border-radius: 6px;
    background: var(--bg);
    color: var(--fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .ncard:hover {
    border-color: var(--border);
  }

  .ncard.sel {
    border-color: var(--accent);
    box-shadow: 0 1px 4px rgb(0 0 0 / 0.08);
  }

  .ntop {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .ntitle {
    flex: 1;
    min-width: 0;
    font-size: 13px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .npin {
    font-size: 11px;
  }

  .nprev {
    font-size: 12px;
    color: var(--fg-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ndate {
    font-size: 11px;
    color: var(--fg-muted);
  }

  .ndirty {
    color: #b45309;
  }

  .nempty {
    margin: 24px 8px;
    text-align: center;
    font-size: 12.5px;
    color: var(--fg-muted);
  }

  .neditor {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }

  .ebar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
    height: 40px;
    padding: 0 14px;
    border-bottom: 1px solid rgb(0 0 0 / 0.08);
    background: rgb(255 255 255 / 0.55);
  }

  .palette {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .pdot {
    width: 16px;
    height: 16px;
    padding: 0;
    border: 2px solid transparent;
    border-radius: 50%;
    cursor: pointer;
  }

  .pdot.on {
    border-color: #222;
    transform: scale(1.1);
  }

  .estate {
    font-size: 12px;
    color: var(--fg-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .eacts {
    margin-left: auto;
    display: flex;
    gap: 6px;
  }

  .nbtn {
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg);
    color: var(--fg);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }

  .nbtn:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .nbtn:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .nbtn.primary {
    border-color: var(--accent);
    background: var(--accent);
    color: #fff;
  }

  .nbtn.pinned {
    border-color: var(--accent);
    color: var(--accent-text);
    font-weight: 600;
  }

  .nbtn.danger {
    color: #c50f1f;
  }

  .etitle {
    flex: none;
    padding: 14px 18px 8px;
    border: 0;
    outline: none;
    background: transparent;
    color: #1f2328;
    font: inherit;
    font-size: 18px;
    font-weight: 700;
  }

  .ebody {
    flex: 1;
    min-height: 0;
    padding: 6px 18px 16px;
    border: 0;
    outline: none;
    resize: none;
    background: transparent;
    color: #1f2328;
    font: inherit;
    font-size: 13.5px;
    line-height: 1.65;
  }

  .efoot {
    flex: none;
    display: flex;
    justify-content: space-between;
    padding: 5px 16px;
    border-top: 1px solid rgb(0 0 0 / 0.08);
    background: rgb(255 255 255 / 0.45);
    font-size: 11.5px;
    color: var(--fg-muted);
  }

  .enone {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    color: var(--fg-muted);
    font-size: 13.5px;
  }
</style>

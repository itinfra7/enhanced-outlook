<script lang="ts">
  // 검색창. 한글 IME 조합 중에는 검색하지 않는다(조합이 끝나면 잠시 뒤 검색, Enter는 바로).
  // 조합 중 Enter(isComposing, keyCode 229)는 조합 확정용이라 무시한다.
  interface Props {
    value: string;
    scopeAll: boolean;
    folderName: string;
    onsearch: (q: string) => void;
    onclear: () => void;
    onleave: () => void;
  }

  let { value = $bindable(), scopeAll = $bindable(), folderName, onsearch, onclear, onleave }: Props =
    $props();

  let box: HTMLDivElement;
  let input: HTMLInputElement;
  let composing = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  // 세부 검색 필터 드롭다운
  let filterOpen = $state(false);
  let fFrom = $state('');
  let fTo = $state('');
  let fCc = $state('');
  let fSubject = $state('');
  let fBody = $state('');
  let fAttach = $state('');
  let fDateFrom = $state('');
  let fDateTo = $state('');
  let fRead = $state<'' | 'unread' | 'read'>('');
  let fHasAttach = $state(false);
  let fFlagged = $state(false);
  let fPinned = $state(false);
  let fImportance = $state<'' | '높음' | '보통' | '낮음'>('');

  function schedule(delay = 250) {
    clearTimeout(timer);
    // 그새 다음 글자 조합이 시작됐으면 건너뛴다(그 조합이 끝날 때 다시 잡는다).
    timer = setTimeout(() => {
      if (!composing) onsearch(value);
    }, delay);
  }

  function oninput(e: Event) {
    if (composing || (e as InputEvent).isComposing) return;
    if (!value.trim()) {
      clearTimeout(timer);
      onclear();
      return;
    }
    schedule();
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Enter') {
      e.preventDefault();
      clearTimeout(timer);
      filterOpen = false;
      if (value.trim()) onsearch(value);
      else onclear();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      if (filterOpen) {
        filterOpen = false;
        return;
      }
      clearTimeout(timer);
      value = '';
      onclear();
      onleave();
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      onleave();
    }
  }

  function toggleScope() {
    scopeAll = !scopeAll;
    if (value.trim()) onsearch(value);
  }

  function quote(v: string): string {
    const s = v.trim();
    return /\s/.test(s) ? `"${s.replaceAll('"', '')}"` : s;
  }

  function applyFilters(e: Event) {
    e.preventDefault();
    const parts: string[] = [];
    if (fFrom.trim()) parts.push(`보낸 사람:${quote(fFrom)}`);
    if (fTo.trim()) parts.push(`받는 사람:${quote(fTo)}`);
    if (fCc.trim()) parts.push(`참조:${quote(fCc)}`);
    if (fSubject.trim()) parts.push(`제목:${quote(fSubject)}`);
    if (fBody.trim()) parts.push(`본문:${quote(fBody)}`);
    if (fAttach.trim()) parts.push(`첨부:${quote(fAttach)}`);
    if (fDateFrom || fDateTo) {
      parts.push(`기간:${fDateFrom}..${fDateTo}`);
    }
    if (fRead === 'unread') parts.push('안읽음:예');
    else if (fRead === 'read') parts.push('읽음:예');
    if (fHasAttach) parts.push('첨부있음:예');
    if (fFlagged) parts.push('플래그:예');
    if (fPinned) parts.push('고정:예');
    if (fImportance) parts.push(`중요도:${fImportance}`);
    filterOpen = false;
    value = parts.join(' ');
    if (value.trim()) onsearch(value);
    else onclear();
  }

  function resetFilters() {
    fFrom = '';
    fTo = '';
    fCc = '';
    fSubject = '';
    fBody = '';
    fAttach = '';
    fDateFrom = '';
    fDateTo = '';
    fRead = '';
    fHasAttach = false;
    fFlagged = false;
    fPinned = false;
    fImportance = '';
  }

  function onDocMouseDown(e: MouseEvent) {
    if (filterOpen && box && !box.contains(e.target as Node)) {
      filterOpen = false;
    }
  }

  export function focus() {
    input.focus();
    input.select();
  }
</script>

<svelte:window onmousedown={onDocMouseDown} />

<div class="box" bind:this={box}>
  <div class="input-wrap">
    <input
      bind:this={input}
      bind:value
      class="search"
      type="search"
      placeholder="검색"
      title="보낸 사람: 받는 사람: 참조: 숨은 참조: 제목: 본문: 첨부: 기간:2026-01-01..2026-06-30 안읽음:예 첨부있음:예 플래그:예 고정:예 중요도:높음"
      aria-label="메일 검색"
      autocomplete="off"
      spellcheck="false"
      {oninput}
      {onkeydown}
      oncompositionstart={() => (composing = true)}
      oncompositionend={() => {
        composing = false;
        if (value.trim()) schedule(150);
      }}
    />
    <button
      type="button"
      class="filter-btn"
      class:open={filterOpen}
      title="세부 검색 필터"
      aria-label="세부 검색 필터"
      aria-expanded={filterOpen}
      onclick={() => (filterOpen = !filterOpen)}
    >▾</button>
    {#if filterOpen}
      <form class="popover" onsubmit={applyFilters}>
        <div class="grid">
          <label><span>보낸 사람</span><input type="text" bind:value={fFrom} placeholder="이름 또는 주소" /></label>
          <label><span>받는 사람</span><input type="text" bind:value={fTo} placeholder="이름 또는 주소" /></label>
          <label><span>참조</span><input type="text" bind:value={fCc} placeholder="이름 또는 주소" /></label>
          <label><span>제목</span><input type="text" bind:value={fSubject} placeholder="제목 포함 단어" /></label>
          <label><span>본문</span><input type="text" bind:value={fBody} placeholder="본문 포함 단어" /></label>
          <label><span>첨부 파일</span><input type="text" bind:value={fAttach} placeholder="파일 이름" /></label>
          <div class="row">
            <span>기간</span>
            <div class="dates">
              <input type="date" bind:value={fDateFrom} aria-label="시작일" />
              <span>~</span>
              <input type="date" bind:value={fDateTo} aria-label="종료일" />
            </div>
          </div>
          <div class="row">
            <span>읽음</span>
            <select bind:value={fRead}>
              <option value="">전체</option>
              <option value="unread">안읽음</option>
              <option value="read">읽음</option>
            </select>
          </div>
          <div class="row">
            <span>중요도</span>
            <select bind:value={fImportance}>
              <option value="">전체</option>
              <option value="높음">높음</option>
              <option value="보통">보통</option>
              <option value="낮음">낮음</option>
            </select>
          </div>
          <div class="checks">
            <label class="chk"><input type="checkbox" bind:checked={fHasAttach} /> 첨부 있음</label>
            <label class="chk"><input type="checkbox" bind:checked={fFlagged} /> 플래그</label>
            <label class="chk"><input type="checkbox" bind:checked={fPinned} /> 고정</label>
          </div>
        </div>
        <div class="foot">
          <button type="button" class="pbtn" onclick={resetFilters}>초기화</button>
          <button type="submit" class="pbtn primary">검색</button>
        </div>
      </form>
    {/if}
  </div>
  <button class="scope" onclick={toggleScope} title="검색 범위">
    {scopeAll ? '전체 폴더' : `현재 폴더${folderName ? `: ${folderName}` : ''}`}
  </button>
</div>

<style>
  .box {
    display: flex;
    flex: 1;
    max-width: 720px;
    gap: 6px;
  }

  .input-wrap {
    position: relative;
    display: flex;
    flex: 1;
    min-width: 0;
  }

  .search {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0 30px 0 10px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg);
    color: var(--fg);
    font: inherit;
  }

  .search:focus {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  .filter-btn {
    position: absolute;
    right: 2px;
    top: 2px;
    width: 24px;
    height: 24px;
    border: 0;
    border-radius: 3px;
    background: transparent;
    color: var(--fg-muted);
    font-size: 12px;
    cursor: pointer;
  }

  .filter-btn:hover,
  .filter-btn.open {
    background: var(--bg-hover);
    color: var(--fg);
  }

  .popover {
    position: absolute;
    top: 32px;
    left: 0;
    right: 0;
    min-width: 360px;
    z-index: 60;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.16);
    font-size: 12.5px;
  }

  .grid {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .grid > label,
  .grid > .row {
    display: grid;
    grid-template-columns: 74px 1fr;
    align-items: center;
    gap: 8px;
  }

  .grid span {
    color: var(--fg-muted);
  }

  .grid input[type='text'],
  .grid input[type='date'],
  .grid select {
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg);
    color: var(--fg);
    font: inherit;
    min-width: 0;
  }

  .dates {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .dates input {
    flex: 1;
  }

  .checks {
    display: flex;
    gap: 14px;
    padding-left: 82px;
    margin-top: 2px;
  }

  .chk {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    cursor: pointer;
  }

  .foot {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
    margin-top: 10px;
    padding-top: 8px;
    border-top: 1px solid var(--border);
  }

  .pbtn {
    height: 26px;
    padding: 0 12px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg-pane);
    color: var(--fg);
    font: inherit;
    cursor: pointer;
  }

  .pbtn.primary {
    border-color: var(--accent);
    background: var(--accent);
    color: #fff;
  }

  .scope {
    flex: none;
    max-width: 200px;
    height: 28px;
    padding: 0 10px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    border: 1px solid var(--border);
    border-radius: 4px;
    background: var(--bg-pane);
    color: var(--fg);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
</style>

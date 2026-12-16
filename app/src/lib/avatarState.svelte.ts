// 발신자 얼굴 모달 전역 상태(목록 가상 스크롤의 transform 영향을 받지 않도록 최상위에서 렌더).
export interface AvatarTarget {
  email: string;
  name: string;
}

export const avatarModal = $state<{ current: AvatarTarget | null }>({
  current: null,
});

/** 로그인 등으로 세션이 생기면 아바타 이미지를 다시 불러온다. */
export const avatarEpoch = $state({ v: 0 });

export function refreshAvatars() {
  avatarEpoch.v += 1;
}

export function openAvatarModal(email: string, name: string) {
  if (!email.trim()) return;
  avatarModal.current = { email: email.trim(), name: name.trim() };
}

export function closeAvatarModal() {
  avatarModal.current = null;
}

const PALETTE = [
  '#0078d4',
  '#038387',
  '#498205',
  '#ca5010',
  '#8764b8',
  '#c239b3',
  '#d13438',
  '#4f6bed',
  '#005b70',
  '#8e562e',
];

export function avatarColor(seed: string): string {
  let h = 0;
  for (let i = 0; i < seed.length; i++) {
    h = (h * 31 + seed.charCodeAt(i)) | 0;
  }
  return PALETTE[Math.abs(h) % PALETTE.length];
}

export function avatarInitials(name: string, email: string): string {
  const clean = name.replace(/<[^>]*>/g, '').replace(/["'()]/g, '').trim();
  const base = clean || email.split('@')[0] || '?';
  // 한글 이름: 첫 1~2글자(공백이 있으면 앞/뒤 첫 글자)
  const parts = base.split(/\s+/).filter(Boolean);
  if (parts.length >= 2) {
    return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase();
  }
  const chars = [...base];
  if (chars.length === 0) return '?';
  if (/[\uAC00-\uD7A3]/.test(chars[0])) {
    return chars.slice(0, Math.min(2, chars.length)).join('');
  }
  return chars.slice(0, Math.min(2, chars.length)).join('').toUpperCase();
}

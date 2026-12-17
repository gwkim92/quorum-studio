// 브라우저가 빈 MIME 또는 운영체제별 별칭을 보낼 수 있어 문서는 확장자로 정규화합니다.
// 실제 파일 내용은 업로드를 받는 서버에서 검증합니다.
export const maxAttachments = 4;
export const maxAttachmentBytes = 6 * 1024 * 1024;
export const documentTypes = Object.freeze({
  pdf: 'application/pdf',
  docx: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
  xlsx: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
  pptx: 'application/vnd.openxmlformats-officedocument.presentationml.presentation',
  hwp: 'application/x-hwp',
  hwpx: 'application/vnd.hancom.hwpx',
  txt: 'text/plain',
  md: 'text/markdown',
  csv: 'text/csv',
  tsv: 'text/tab-separated-values',
  json: 'application/json',
  doc: 'application/msword',
  xls: 'application/vnd.ms-excel',
  ppt: 'application/vnd.ms-powerpoint',
});

export function documentMimeType(name) {
  if (typeof name !== 'string') return;
  const ext = /\.([a-z]+)$/iu.exec(name)?.[1].toLowerCase();
  return Object.hasOwn(documentTypes, ext) ? documentTypes[ext] : undefined;
}

import { afterEach, expect, it, vi } from 'vitest';
import { createApi } from '../api';

afterEach(() => vi.unstubAllGlobals());

it('pins attachment and export downloads to their source archive', () => {
  const first = createApi('first');
  const second = createApi('second');
  expect(first.attachmentUrl('same-id', 'a0')).toContain('archive_id=first');
  expect(second.emlUrl('same-id')).toContain('archive_id=second');
  expect(first.exportUrl({query:'a & b'}, 'pdf')).toContain('archive_id=first');
  expect(first.messagePdfUrl('same-id')).toContain('archive_id=first');
});

it('displays structured archive errors as useful text', async () => {
  vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(JSON.stringify({detail:{code:'corrupt_archive',message:'The file is damaged.'}}), {status:422})));
  await expect(createApi().open('/broken.pst')).rejects.toThrow('The file is damaged.');
});

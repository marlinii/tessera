import { useEffect, useState } from 'react';

import { api } from '../api';
import type { UnreadableFile } from '../types';

function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] ?? path;
}

/**
 * The files the library has but this build cannot read.
 *
 * They were kept, not skipped: the owner has these photos, and a library that
 * pretended otherwise would be lying about what it holds. Nothing here is
 * work — no pass will ask for them again until a decoder that can read them
 * arrives, and then every one of them is picked up without the owner doing
 * anything (spec §5.1).
 */
export function Unreadable() {
  const [files, setFiles] = useState<UnreadableFile[] | null>(null);
  const [decoder, setDecoder] = useState<number | null>(null);

  useEffect(() => {
    let live = true;
    api
      .unreadable()
      .then((r) => {
        if (!live) return;
        setFiles(r.files);
        setDecoder(r.decoder_version);
      })
      .catch(() => {
        if (live) setFiles([]);
      });
    return () => {
      live = false;
    };
  }, []);

  if (files === null) return <div className="empty">Reading…</div>;
  if (files.length === 0) {
    return <div className="empty">Every file in the library could be read.</div>;
  }
  return (
    <>
      <p className="event-summary">
        {files.length} {files.length === 1 ? 'file is' : 'files are'} in the library but could not
        be read by decoder build {decoder}. They are kept as they are, and will be read when a
        build that understands them arrives — there is nothing to do here.
      </p>
      <div className="failures">
        {files.map((f) => (
          <div className="failure" key={f.photo_id}>
            <div className="failure-name" title={f.file_path}>
              {basename(f.file_path)}
            </div>
            <div className="failure-why">{f.reason}</div>
            <div className="failure-path">
              <bdi>{f.file_path}</bdi>
            </div>
          </div>
        ))}
      </div>
    </>
  );
}

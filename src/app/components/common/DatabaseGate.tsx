'use client';

import { useEffect, useState, type ReactNode } from 'react';
import { isTauri, waitForDatabase } from '@/app/lib/ipc';
import { setRecoveryDatabaseIdentity } from '@/app/lib/recovery-storage';

/** Child effects cannot issue database commands until migration has finished. */
export function DatabaseGate({ children }: { children: ReactNode }) {
  const [status, setStatus] = useState<'waiting' | 'ready' | 'failed'>(() =>
    isTauri() ? 'waiting' : 'ready'
  );
  const [error, setError] = useState('');

  useEffect(() => {
    if (!isTauri()) return;
    let cancelled = false;
    void waitForDatabase()
      .then((identity) => {
        if (cancelled) return;
        setRecoveryDatabaseIdentity(identity);
        setStatus('ready');
      })
      .catch((reason: unknown) => {
        if (cancelled) return;
        setError(String(reason));
        setStatus('failed');
      });
    return () => {
      cancelled = true;
    };
  }, []);

  if (status === 'ready') return children;
  return (
    <main className="page" style={{ maxWidth: 720, margin: '80px auto' }}>
      <h1 className="page-title">
        WordBrain<em>.</em>
      </h1>
      {status === 'failed' ? (
        <div role="alert">
          <h2>Could not open your learning database</h2>
          <p>
            Learning is paused until the database can be opened. Restart the app after resolving
            this error.
          </p>
          <pre style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>{error}</pre>
        </div>
      ) : (
        <p role="status">Preparing your learning database…</p>
      )}
    </main>
  );
}

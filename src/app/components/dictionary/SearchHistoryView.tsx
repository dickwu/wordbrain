'use client';

import { useEffect, useState } from 'react';
import { App, Empty } from 'antd';
import { Icons } from '@/app/components/shell/Icons';
import {
  clearLookupHistoryPersisted,
  loadLookupHistoryPersisted,
  type LookupHistoryItem,
  removeLookupHistoryWordPersisted,
  subscribeLookupHistory,
} from '@/app/lib/lookup-history';

interface SearchHistoryViewProps {
  onSearch: (word: string) => void;
}

function groupHistory(rows: LookupHistoryItem[]) {
  const today = new Date();
  const yesterday = new Date(today);
  yesterday.setDate(today.getDate() - 1);
  const groups: Record<string, LookupHistoryItem[]> = {
    Today: [],
    Yesterday: [],
    Earlier: [],
    Recent: [],
  };
  for (const row of rows) {
    const date = row.lastLookedUpAt ? new Date(row.lastLookedUpAt) : null;
    if (!date || !Number.isFinite(date.getTime())) groups.Recent.push(row);
    else if (date.toDateString() === today.toDateString()) groups.Today.push(row);
    else if (date.toDateString() === yesterday.toDateString()) groups.Yesterday.push(row);
    else groups.Earlier.push(row);
  }
  return Object.entries(groups).map(([day, items]) => ({ day, items }));
}

export function SearchHistoryView({ onSearch }: SearchHistoryViewProps) {
  const { message } = App.useApp();
  const [history, setHistory] = useState<LookupHistoryItem[]>([]);
  const [filter, setFilter] = useState('');

  useEffect(() => {
    let revision = 0;
    const refresh = () => {
      const current = ++revision;
      void loadLookupHistoryPersisted().then((rows) => {
        if (current === revision) setHistory(rows);
      });
    };
    refresh();
    const unsubscribe = subscribeLookupHistory(refresh);
    return () => {
      revision++;
      unsubscribe();
    };
  }, []);

  const filtered = filter.trim()
    ? history.filter(({ lemma }) => lemma.toLowerCase().includes(filter.toLowerCase().trim()))
    : history;

  const groups = groupHistory(filtered);

  return (
    <div className="page" style={{ maxWidth: 880 }}>
      <div className="page-header">
        <div>
          <div className="page-eyebrow">Dictionary log · {history.length} entries</div>
          <h1 className="page-title">
            Searches<em>.</em>
          </h1>
          <p className="page-sub">
            Every word you&rsquo;ve looked up, in order. Click to repeat the lookup.
          </p>
        </div>
        <div style={{ width: 280 }}>
          <input
            className="input"
            placeholder="Filter searches…"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
          />
        </div>
      </div>

      {history.length === 0 ? (
        <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="No searched words yet." />
      ) : filtered.length === 0 ? (
        <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="Nothing matches that filter." />
      ) : (
        groups.map((group) =>
          group.items.length === 0 ? null : (
            <div key={group.day} className="srch-group">
              <div className="srch-day">
                <span className="page-eyebrow" style={{ margin: 0 }}>
                  {group.day}
                </span>
                <span className="srch-rule" />
                <span className="small dim mono">{group.items.length}</span>
              </div>
              {group.items.map(({ lemma: word, lastLookedUpAt }) => (
                <div
                  key={word}
                  className="srch-row"
                  role="button"
                  tabIndex={0}
                  onClick={() => onSearch(word)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' || e.key === ' ') onSearch(word);
                  }}
                >
                  <div className="srch-time mono small dim">
                    {group.day === 'Recent' || !lastLookedUpAt
                      ? 'recent'
                      : group.day === 'Earlier'
                        ? new Date(lastLookedUpAt).toLocaleDateString()
                        : new Date(lastLookedUpAt).toLocaleTimeString(undefined, {
                            hour: '2-digit',
                            minute: '2-digit',
                          })}
                  </div>
                  <div>
                    <span className="serif srch-word">{word}</span>
                  </div>
                  <button
                    type="button"
                    className="btn ghost sm"
                    aria-label={`Remove ${word}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      void removeLookupHistoryWordPersisted(word).catch((error) =>
                        message.error(`Remove failed: ${error}`)
                      );
                    }}
                    style={{ padding: 4 }}
                  >
                    <Icons.X size={11} />
                  </button>
                  <Icons.ChevR size={12} />
                </div>
              ))}
            </div>
          )
        )
      )}

      {history.length > 0 && (
        <div className="row" style={{ marginTop: 24, justifyContent: 'flex-end' }}>
          <button
            type="button"
            className="btn ghost sm"
            onClick={() => {
              void clearLookupHistoryPersisted().catch((error) =>
                message.error(`Clear history failed: ${error}`)
              );
            }}
            style={{ color: 'var(--outside-line)' }}
          >
            Clear history
          </button>
        </div>
      )}

      <style>{`
        .srch-group { margin-bottom: 32px; }
        .srch-day { display: flex; align-items: center; gap: 12px; margin-bottom: 12px; }
        .srch-rule { flex: 1; height: 1px; background: var(--rule); }
        .srch-row {
          display: grid; grid-template-columns: 100px 1fr 28px 20px;
          gap: 16px; padding: 12px 14px; align-items: center;
          border-bottom: 1px solid var(--rule-soft); cursor: pointer;
        }
        .srch-row:hover { background: var(--paper-2); }
        .srch-word { font-size: 18px; font-weight: 500; color: var(--ink); letter-spacing: -0.01em; }
      `}</style>
    </div>
  );
}

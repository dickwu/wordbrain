'use client';

import { useQueryClient } from '@tanstack/react-query';
import { refreshLearningCount } from '@/app/stores/learningStore';
import { createContext, useContext, useEffect, useMemo, useRef, useState } from 'react';
import {
  Alert,
  App as AntApp,
  Button,
  Empty,
  Input,
  Modal,
  Select,
  Space,
  Spin,
  Tag,
  theme,
  Typography,
} from 'antd';
import {
  ArrowLeftOutlined,
  CheckOutlined,
  LinkOutlined,
  PlusOutlined,
  SearchOutlined,
  SettingOutlined,
  UserOutlined,
} from '@ant-design/icons';
import {
  listRemoteDictionaries,
  lookupRemoteDictionary,
  type DictionaryLookupEntry,
  type DictionaryLookupResult,
  type RemoteDictionary,
} from '@/app/lib/dict';
import { addToSrs, isInSrs, isTauri } from '@/app/lib/ipc';
import {
  isLookupCandidate,
  normalizeLookupQuery,
  recordLookupHistoryPersisted,
} from '@/app/lib/lookup-history';
import { refreshDueCount } from '@/app/stores/srsStore';
import { looksLikeNameToken, useWordStore } from '@/app/stores/wordStore';
import { DictionaryEntryFrame } from './DictionaryEntryFrame';
import { DictionaryMissReport } from './DictionaryMissReport';

const { Text, Title } = Typography;

/** Idle time after the last keystroke before auto-firing the dictionary lookup. */
const AUTO_SEARCH_DEBOUNCE_MS = 450;

export { isLookupCandidate, normalizeLookupQuery };
// Re-exported for back-compat; the implementation now lives with the shared
// renderer in DictionaryEntryFrame.
export { buildDictionaryFrameSrcDoc } from './DictionaryEntryFrame';

interface WordLookupModalProps {
  visible: boolean;
  initialQuery: string;
  /** Original surface form when it differs from the lookup key. */
  surface?: string;
  /** When true and `initialQuery` is non-empty, fire `runLookup` once on mount. */
  autoSearch?: boolean;
  onClose: () => void;
  onOpenSettings?: () => void;
  onShowLinked?: (lemma: string) => void;
  onAddToLearning?: (
    input: LearningCaptureInput
  ) => LearningCaptureOutcome | void | Promise<LearningCaptureOutcome | void>;
}

export interface LearningCaptureOutcome {
  already_scheduled?: boolean;
}

export interface LearningCaptureInput {
  lemma: string;
  surface: string;
  focus_sense: string;
  accepted_answers: string[];
  dictionary_slug: string | null;
  dictionary_name: string | null;
  entry_headword: string | null;
  prompt_snapshot: {
    query: string;
    html: string | null;
    text: string | null;
  };
}

export const LearningCaptureContext = createContext<
  | ((
      input: LearningCaptureInput
    ) => LearningCaptureOutcome | void | Promise<LearningCaptureOutcome | void>)
  | null
>(null);

interface LookupSnapshot {
  query: string;
  selectedDictionarySlug: string | null;
  result: DictionaryLookupResult;
  activeEntryIndex: number;
}

export function WordLookupModal({
  visible,
  initialQuery,
  surface,
  autoSearch = false,
  onClose,
  onOpenSettings,
  onShowLinked,
  onAddToLearning,
}: WordLookupModalProps) {
  const { message } = AntApp.useApp();
  const queryClient = useQueryClient();
  const [marking, setMarking] = useState(false);
  const [listError, setListError] = useState<string | null>(null);
  const contextualAddToLearning = useContext(LearningCaptureContext);
  const addToLearning = onAddToLearning ?? contextualAddToLearning;
  const [query, setQuery] = useState(initialQuery);
  const [selectedDictionarySlug, setSelectedDictionarySlug] = useState<string | null>(null);
  const [dictionaries, setDictionaries] = useState<RemoteDictionary[]>([]);
  const [result, setResult] = useState<DictionaryLookupResult | null>(null);
  const [activeEntryIndex, setActiveEntryIndex] = useState(0);
  const [entryHistory, setEntryHistory] = useState<LookupSnapshot[]>([]);
  const [loading, setLoading] = useState(false);
  const [loadingDictionaries, setLoadingDictionaries] = useState(false);
  const [addingToSrs, setAddingToSrs] = useState(false);
  const [focusSense, setFocusSense] = useState('');
  const [acceptedAnswers, setAcceptedAnswers] = useState('');
  const [learningNotice, setLearningNotice] = useState<string | null>(null);
  const [srsStatus, setSrsStatus] = useState<{ lemma: string; inSrs: boolean } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const requestId = useRef(0);
  const ranAutoRef = useRef(false);
  // The last query we actually issued a lookup for. Lets the debounced
  // auto-search skip queries already shown — the on-mount autoSearch path,
  // runLookup's trailing-whitespace normalization, linked-entry navigation,
  // and the Back button — so typing is the only thing that re-fires it.
  const lastLookupRef = useRef(initialQuery.trim());

  const dictionaryOptions = useMemo(
    () => [
      { value: 'all', label: 'All API dictionaries' },
      ...dictionaries.map((dict) => ({
        value: dict.slug,
        label: dict.name,
      })),
    ],
    [dictionaries]
  );

  const activeEntry = result?.entries[activeEntryIndex] ?? null;
  const actionLemma = normalizeLookupQuery(query);
  const surfaceLabel =
    actionLemma === normalizeLookupQuery(initialQuery)
      ? surface?.trim() || query.trim()
      : query.trim();
  const canIgnoreName = Boolean(actionLemma && surfaceLabel && looksLikeNameToken(surfaceLabel));
  const srsStatusMatchesAction = srsStatus?.lemma === actionLemma;
  const actionLemmaInSrs = Boolean(srsStatusMatchesAction && srsStatus?.inSrs);
  const showAddToSrs =
    Boolean(actionLemma) && (!isTauri() || (srsStatusMatchesAction && !actionLemmaInSrs));

  useEffect(() => {
    if (!isTauri()) return;
    let cancelled = false;
    setLoadingDictionaries(true);
    listRemoteDictionaries()
      .then((items) => {
        if (!cancelled) {
          setDictionaries(items);
        }
      })
      .catch((e) => {
        if (!cancelled) setListError(String(e));
      })
      .finally(() => {
        if (!cancelled) setLoadingDictionaries(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!visible || !actionLemma) {
      setSrsStatus(null);
      return;
    }
    if (!isTauri()) {
      setSrsStatus({ lemma: actionLemma, inSrs: false });
      return;
    }

    let cancelled = false;
    setSrsStatus(null);
    isInSrs(actionLemma)
      .then((inSrs) => {
        if (!cancelled) setSrsStatus({ lemma: actionLemma, inSrs });
      })
      .catch((e) => {
        console.warn('[wordbrain] is_in_srs failed', e);
        if (!cancelled) setSrsStatus({ lemma: actionLemma, inSrs: false });
      });
    return () => {
      cancelled = true;
    };
  }, [visible, actionLemma]);

  const changeTarget = (nextQuery: string, slug: string | null) => {
    ++requestId.current;
    setQuery(nextQuery);
    setSelectedDictionarySlug(slug);
    setLoading(false);
    setResult(null);
    setActiveEntryIndex(0);
    setErr(null);
    lastLookupRef.current = '';
    if (nextQuery.trim() !== query.trim() || slug !== selectedDictionarySlug) {
      setFocusSense('');
      setAcceptedAnswers('');
      setLearningNotice(null);
    }
  };

  const runLookup = async (
    overrideQuery?: string,
    opts?: { dictionarySlug?: string | null; pushHistory?: boolean }
  ) => {
    const trimmed = (overrideQuery ?? query).trim();
    if (!trimmed) return;
    const dictionarySlug =
      opts && Object.prototype.hasOwnProperty.call(opts, 'dictionarySlug')
        ? (opts.dictionarySlug ?? null)
        : selectedDictionarySlug;
    if (opts?.pushHistory && result) {
      setEntryHistory((items) =>
        [
          ...items,
          {
            query,
            selectedDictionarySlug,
            result,
            activeEntryIndex,
          },
        ].slice(-20)
      );
    }
    changeTarget(trimmed, dictionarySlug);
    const id = requestId.current;
    lastLookupRef.current = trimmed;
    setLoading(true);
    try {
      await recordLookupHistoryPersisted(trimmed);
      if (id !== requestId.current) return;
      const limit = 4;
      const next = await lookupRemoteDictionary(trimmed, {
        dictionarySlug,
        limit,
      });
      if (id !== requestId.current) return;
      if (next.query.trim().toLowerCase() === trimmed.toLowerCase()) setResult(next);
    } catch (e) {
      if (id === requestId.current) setErr(String(e));
    } finally {
      if (id === requestId.current) setLoading(false);
    }
  };

  // Auto-fire the API dictionary lookup once the dictionaries list is
  // loaded, when caller asked for it (double-click / clipboard path). Guarded
  // so we never refire if the user later edits the query.
  useEffect(() => {
    if (!autoSearch || ranAutoRef.current) return;
    if (loadingDictionaries) return;
    if (!query.trim()) return;
    ranAutoRef.current = true;
    void runLookup();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autoSearch, loadingDictionaries, query]);

  // Auto-search: fire the lookup automatically a short beat after the user
  // stops typing, so they never have to press Enter or click Search. Debounced
  // per keystroke and skipped for any query we've already looked up (see
  // lastLookupRef) so it never duplicates the autoSearch path or re-fetches
  // after Back / linked-entry navigation.
  useEffect(() => {
    if (!visible) return;
    const trimmed = query.trim();
    if (!trimmed || trimmed === lastLookupRef.current) return;
    const handle = setTimeout(() => {
      if (trimmed !== lastLookupRef.current) void runLookup();
    }, AUTO_SEARCH_DEBOUNCE_MS);
    return () => clearTimeout(handle);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [query, visible, selectedDictionarySlug]);

  const openSettings = () => {
    onClose();
    onOpenSettings?.();
  };

  const markWord = async (asName: boolean) => {
    if (!isTauri() || !actionLemma || marking) return;
    setMarking(true);
    try {
      if (asName) {
        await useWordStore.getState().markKnownName(actionLemma);
        message.success(`Ignored name "${surfaceLabel}"`);
      } else {
        await useWordStore.getState().markKnown(actionLemma);
        void queryClient.invalidateQueries({ queryKey: ['words'] });
        void refreshLearningCount();
        message.success(`Marked "${surfaceLabel}" as known`);
      }
      onClose();
    } catch (error) {
      message.error(`Could not save "${surfaceLabel}": ${error}`);
    } finally {
      setMarking(false);
    }
  };

  const handleAddToSrs = async () => {
    if (!isTauri() || !actionLemma) return;
    setAddingToSrs(true);
    try {
      if (addToLearning) {
        const focus = focusSense.trim();
        if (!focus) {
          message.warning('Choose the focus sense before adding this word.');
          return;
        }
        setLearningNotice(null);
        const outcome = await addToLearning({
          lemma: actionLemma,
          surface: surfaceLabel || actionLemma,
          focus_sense: focus,
          accepted_answers: acceptedAnswers
            .split(',')
            .map((item) => item.trim())
            .filter(Boolean),
          dictionary_slug: selectedDictionarySlug,
          dictionary_name: activeEntry?.dictionary_name ?? null,
          entry_headword: activeEntry?.headword ?? null,
          prompt_snapshot: {
            query: result?.query ?? actionLemma,
            html: activeEntry?.definition_page_html ?? activeEntry?.definition_html ?? null,
            text: activeEntry?.definition_text ?? null,
          },
        });
        if (outcome?.already_scheduled) {
          const notice = `"${actionLemma}" is already in learning; keeping the existing focus.`;
          message.info(notice);
          setLearningNotice(notice);
        } else {
          const notice = `Added "${actionLemma}" to learning.`;
          message.success(notice);
          setLearningNotice(notice);
        }
        setSrsStatus({ lemma: actionLemma, inSrs: true });
      } else {
        const out = await addToSrs(actionLemma);
        if (out.already_scheduled) {
          message.info(`"${actionLemma}" is already in your review queue.`);
        } else {
          message.success(`Added "${actionLemma}" to the review queue.`);
        }
        setSrsStatus({ lemma: actionLemma, inSrs: true });
        await refreshDueCount();
      }
    } catch (e) {
      message.error(`Failed to add to SRS: ${e}`);
    } finally {
      setAddingToSrs(false);
    }
  };

  const showLinked = () => {
    if (!actionLemma || !onShowLinked) return;
    onShowLinked(actionLemma);
    onClose();
  };

  const navigateLinkedEntry = (nextQuery: string, dictionarySlug?: string) => {
    if (addingToSrs || marking) return;
    const trimmed = nextQuery.trim();
    if (!trimmed) return;
    void runLookup(trimmed, {
      dictionarySlug: dictionarySlug || selectedDictionarySlug,
      pushHistory: true,
    });
  };

  const goBack = () => {
    const previous = entryHistory[entryHistory.length - 1];
    if (!previous) return;
    setEntryHistory((items) => items.slice(0, -1));
    changeTarget(previous.query, previous.selectedDictionarySlug);
    lastLookupRef.current = previous.query.trim();
    setResult(previous.result);
    setActiveEntryIndex(previous.activeEntryIndex);
    setErr(null);
  };

  return (
    <Modal
      title={
        <Space size={8} wrap>
          <span>Dictionary</span>
          {actionLemma && <Tag color="blue">{actionLemma}</Tag>}
          {surfaceLabel && surfaceLabel.toLowerCase() !== actionLemma && (
            <Tag color="default">seen as {surfaceLabel}</Tag>
          )}
        </Space>
      }
      open={visible}
      onCancel={onClose}
      footer={null}
      width="min(1040px, calc(100vw - 32px))"
      styles={{ body: { paddingTop: 12 } }}
    >
      <Space orientation="vertical" style={{ width: '100%' }} size={12}>
        {!isTauri() && (
          <Alert
            type="info"
            showIcon
            title="Browser preview. Saving words requires the desktop app, as does dictionary lookup."
          />
        )}

        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'repeat(auto-fit, minmax(min(260px, 100%), 1fr))',
            gap: 8,
          }}
        >
          <Select
            size="small"
            value={selectedDictionarySlug ?? 'all'}
            style={{ width: '100%' }}
            options={dictionaryOptions}
            disabled={addingToSrs || marking}
            onChange={(value) => {
              const dictionarySlug = value === 'all' ? null : value;
              if (query.trim()) void runLookup(query, { dictionarySlug });
              else changeTarget(query, dictionarySlug);
            }}
          />
          <Space.Compact style={{ width: '100%' }}>
            <Input
              value={query}
              disabled={addingToSrs || marking}
              onChange={(e) => changeTarget(e.target.value, selectedDictionarySlug)}
              onPressEnter={() => void runLookup()}
              placeholder="Look up a word"
              autoFocus
            />
            <Button
              type="primary"
              icon={<SearchOutlined />}
              loading={loading}
              disabled={!query.trim()}
              onClick={() => void runLookup()}
            >
              Search
            </Button>
          </Space.Compact>
        </div>

        <Space wrap>
          {entryHistory.length > 0 && (
            <Button icon={<ArrowLeftOutlined />} disabled={addingToSrs || marking} onClick={goBack}>
              Back
            </Button>
          )}
          <Button
            type="primary"
            icon={<CheckOutlined />}
            disabled={!isTauri() || !actionLemma || marking || addingToSrs}
            onClick={() => void markWord(false)}
          >
            Mark known
          </Button>
          {canIgnoreName && (
            <Button
              icon={<UserOutlined />}
              disabled={!isTauri() || marking || addingToSrs}
              onClick={() => void markWord(true)}
            >
              Ignore name
            </Button>
          )}
          {showAddToSrs && (
            <Button
              icon={<PlusOutlined />}
              loading={addingToSrs}
              disabled={!isTauri() || !actionLemma || marking}
              onClick={handleAddToSrs}
            >
              {addToLearning ? 'Add to Learning' : 'Add to SRS'}
            </Button>
          )}
          {onShowLinked && (
            <Button icon={<LinkOutlined />} disabled={!actionLemma} onClick={showLinked}>
              Linked docs
            </Button>
          )}
        </Space>

        {isTauri() && showAddToSrs && addToLearning && (
          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(auto-fit, minmax(min(260px, 100%), 1fr))',
              gap: 8,
            }}
          >
            <Input
              value={focusSense}
              onChange={(event) => setFocusSense(event.target.value)}
              placeholder="Focus sense, e.g. short-lived"
              aria-label="Focus sense"
            />
            <Input
              value={acceptedAnswers}
              onChange={(event) => setAcceptedAnswers(event.target.value)}
              placeholder="Accepted answers, comma-separated"
              aria-label="Accepted answers"
            />
          </div>
        )}

        {learningNotice && (
          <Text type="secondary" aria-live="polite">
            {learningNotice}
          </Text>
        )}

        <DictionaryApiPane
          loadingDictionaries={loadingDictionaries}
          dictionaries={dictionaries}
          loading={loading}
          result={result}
          activeEntry={activeEntry}
          activeEntryIndex={activeEntryIndex}
          err={listError ?? err}
          onEntryChange={setActiveEntryIndex}
          onNavigateEntry={navigateLinkedEntry}
          onOpenSettings={onOpenSettings ? openSettings : undefined}
          dictionarySlug={selectedDictionarySlug}
        />
      </Space>
    </Modal>
  );
}

interface DictionaryApiPaneProps {
  loadingDictionaries: boolean;
  dictionaries: RemoteDictionary[];
  loading: boolean;
  result: DictionaryLookupResult | null;
  activeEntry: DictionaryLookupEntry | null;
  activeEntryIndex: number;
  err: string | null;
  onEntryChange: (index: number) => void;
  onNavigateEntry: (query: string, dictionarySlug?: string) => void;
  onOpenSettings?: () => void;
  dictionarySlug: string | null;
}

function DictionaryApiPane({
  loadingDictionaries,
  dictionaries,
  loading,
  result,
  activeEntry,
  activeEntryIndex,
  err,
  onEntryChange,
  onNavigateEntry,
  onOpenSettings,
  dictionarySlug,
}: DictionaryApiPaneProps) {
  if (loadingDictionaries) return <Spin size="small" />;
  if (dictionaries.length === 0) {
    if (err) return <Alert type="warning" showIcon title={err} />;
    return (
      <Empty description="No API dictionaries configured">
        {onOpenSettings && (
          <Button icon={<SettingOutlined />} onClick={onOpenSettings}>
            Settings
          </Button>
        )}
      </Empty>
    );
  }

  return (
    <div>
      {err && <Alert type="warning" showIcon title={err} style={{ marginBottom: 8 }} />}
      {loading && <Spin size="small" />}

      {result && !loading && result.entries.length === 0 && (
        <Empty description={`No entry for "${result.query}"`}>
          <Space wrap>
            {isTauri() && (
              <DictionaryMissReport
                key={`${result.query}\u0000${dictionarySlug ?? ''}`}
                query={result.query}
                dictionarySlug={dictionarySlug}
                returned={[]}
                missing
              />
            )}
            {onOpenSettings && (
              <Button icon={<SettingOutlined />} onClick={onOpenSettings}>
                Settings
              </Button>
            )}
          </Space>
        </Empty>
      )}

      {result && !loading && activeEntry && (
        <>
          <DictionaryPage
            entries={result.entries}
            activeEntry={activeEntry}
            activeEntryIndex={activeEntryIndex}
            elapsedMs={result.elapsed_ms}
            onEntryChange={onEntryChange}
            onNavigateEntry={onNavigateEntry}
          />
          {isTauri() && (
            <div style={{ display: 'flex', justifyContent: 'flex-end', marginTop: 4 }}>
              <DictionaryMissReport
                key={`${result.query}\u0000${dictionarySlug ?? ''}`}
                query={result.query}
                dictionarySlug={
                  dictionarySlug ??
                  (activeEntry.dictionary_slug?.trim() ? activeEntry.dictionary_slug : null)
                }
                returned={result.entries
                  .map((entry) => entry.lookup_key?.trim() || entry.headword)
                  .filter(Boolean)}
              />
            </div>
          )}
        </>
      )}
    </div>
  );
}

function DictionaryPage({
  entries,
  activeEntry,
  activeEntryIndex,
  elapsedMs,
  onEntryChange,
  onNavigateEntry,
}: {
  entries: DictionaryLookupEntry[];
  activeEntry: DictionaryLookupEntry;
  activeEntryIndex: number;
  elapsedMs: number;
  onEntryChange: (index: number) => void;
  onNavigateEntry: (query: string, dictionarySlug?: string) => void;
}) {
  const { token } = theme.useToken();

  return (
    <div
      style={{
        display: 'flex',
        flexWrap: 'wrap',
        gap: 12,
        minHeight: 520,
      }}
    >
      {entries.length > 1 && (
        <div
          style={{
            border: `1px solid ${token.colorBorderSecondary}`,
            borderRadius: 6,
            flex: '0 1 220px',
            overflow: 'hidden',
          }}
        >
          {entries.map((entry, index) => (
            <button
              key={`${entry.dictionary_id}-${entry.headword}-${index}`}
              type="button"
              onClick={() => onEntryChange(index)}
              style={{
                width: '100%',
                border: 0,
                borderBottom:
                  index === entries.length - 1 ? 0 : `1px solid ${token.colorBorderSecondary}`,
                padding: '10px 12px',
                textAlign: 'left',
                background:
                  index === activeEntryIndex ? token.controlItemBgActive : token.colorBgContainer,
                color: token.colorText,
                cursor: 'pointer',
              }}
            >
              <Text strong>{entry.headword}</Text>
              <br />
              <Text type="secondary" style={{ fontSize: 12 }}>
                {entry.dictionary_name}
              </Text>
            </button>
          ))}
        </div>
      )}

      <div style={{ flex: '1 1 420px', minWidth: 0 }}>
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 8,
            marginBottom: 8,
          }}
        >
          <Space size={6} wrap>
            <Title level={5} style={{ margin: 0 }}>
              {activeEntry.headword}
            </Title>
            <Tag color="blue">{activeEntry.dictionary_name}</Tag>
            {activeEntry.resolved_from && <Tag color="gold">from {activeEntry.resolved_from}</Tag>}
          </Space>
          <Text type="secondary" style={{ fontSize: 12 }}>
            {entries.length} result{entries.length === 1 ? '' : 's'} · {elapsedMs} ms
          </Text>
        </div>

        <DictionaryEntryFrame entry={activeEntry} onNavigateEntry={onNavigateEntry} />
      </div>
    </div>
  );
}

'use client';

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  App as AntApp,
  Drawer,
  Empty,
  Form,
  Input,
  List,
  Modal,
  Radio,
  Spin,
  Tag,
  Typography,
} from 'antd';
import {
  addToSrs,
  isTauri,
  updateLearningCardPrompt,
  wordProfile,
  type MaterialForWord,
  type SrsSnapshotIpc,
  type UpdateLearningCardPromptInput,
  type WordProfileIpc,
} from '@/app/lib/ipc';
import { setWordState as setWordStateIpc } from '@/app/lib/words/api';
import { useWordStore } from '@/app/stores/wordStore';
import { refreshDueCount } from '@/app/stores/srsStore';
import { refreshLearningCount } from '@/app/stores/learningStore';

const { Text, Paragraph } = Typography;

const DOC_KINDS = new Set(['paste', 'file', 'url', 'epub', 'epub_chapter']);

/** True for reading materials (vs AI stories / writing submissions). */
export function isDocumentKind(kind: string): boolean {
  return DOC_KINDS.has(kind);
}

/** Group a word's materials into the three learning-trail buckets. */
export function splitMaterials(materials: MaterialForWord[]): {
  docs: MaterialForWord[];
  stories: MaterialForWord[];
  writing: MaterialForWord[];
} {
  return {
    docs: materials.filter((m) => isDocumentKind(m.source_kind)),
    stories: materials.filter((m) => m.source_kind === 'ai_story'),
    writing: materials.filter((m) => m.source_kind === 'writing_submission'),
  };
}

/** Compact relative time: "just now", "5m ago", "3d ago", "in 2d". */
export function formatRelative(ms: number, now = Date.now()): string {
  const diff = ms - now;
  const abs = Math.abs(diff);
  const unit =
    abs < 60_000
      ? ['just now', 'just now']
      : abs < 3_600_000
        ? [`${Math.round(abs / 60_000)}m ago`, `in ${Math.round(abs / 60_000)}m`]
        : abs < 86_400_000
          ? [`${Math.round(abs / 3_600_000)}h ago`, `in ${Math.round(abs / 3_600_000)}h`]
          : [`${Math.round(abs / 86_400_000)}d ago`, `in ${Math.round(abs / 86_400_000)}d`];
  return diff <= 0 ? unit[0] : unit[1];
}

const RATING_META: Record<number, { label: string; color: string }> = {
  1: { label: 'Again', color: '#b46a6a' },
  2: { label: 'Hard', color: '#b48f5a' },
  3: { label: 'Good', color: '#7a9a5a' },
  4: { label: 'Easy', color: '#5a8a9a' },
};

const STATE_TAG: Record<string, { color: string; label: string }> = {
  known: { color: 'green', label: 'known' },
  learning: { color: 'gold', label: 'learning' },
  unknown: { color: 'default', label: 'unknown' },
};

type PromptEditKind = UpdateLearningCardPromptInput['edit_kind'];

interface PromptFormValues {
  focus_sense: string;
  gloss: string;
  part_of_speech: string;
  accepted_forms: string;
  context: string;
  provenance: string;
}

interface ParsedPromptSnapshot {
  focus_sense: string;
  gloss: string | null;
  part_of_speech: string | null;
  accepted_forms: string[];
  context: string | null;
  provenance: string | null;
  snapshot?: unknown;
}

interface WordProfileDrawerProps {
  /** Lemma to profile; when null the drawer is closed. */
  lemma: string | null;
  onClose: () => void;
  /** Open a material; the caller routes by `source_kind` (doc → Reader, story → Story). */
  onOpenMaterial?: (m: MaterialForWord) => void;
  /** Open the dictionary lookup modal for this lemma. */
  onLookup?: (lemma: string) => void;
}

/**
 * The "recall everything" surface: one drawer aggregating a word's entire
 * learning trail — state + level, SRS memory curve and review history,
 * dictionary lookups, and every place the word was encountered or practised
 * (documents, AI stories, writing submissions). Reachable from Reader,
 * Review, Words, Story, Network and Search surfaces.
 */
export function WordProfileDrawer({
  lemma,
  onClose,
  onOpenMaterial,
  onLookup,
}: WordProfileDrawerProps) {
  const { message, modal } = AntApp.useApp();
  const [profile, setProfile] = useState<WordProfileIpc | null>(null);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [mutating, setMutating] = useState(false);
  const [editingCard, setEditingCard] = useState<SrsSnapshotIpc | null>(null);
  const [editKind, setEditKind] = useState<PromptEditKind>('answer_correction');
  const [savingPrompt, setSavingPrompt] = useState(false);
  const [form] = Form.useForm<PromptFormValues>();
  const loadIdRef = useRef(0);

  const reload = useCallback(async (target: string) => {
    const id = ++loadIdRef.current;
    setLoading(true);
    try {
      const p = await wordProfile(target);
      if (id !== loadIdRef.current) return;
      setProfile(p);
      setErr(null);
    } catch (e) {
      if (id !== loadIdRef.current) return;
      setErr(String(e));
      setProfile(null);
    } finally {
      if (id === loadIdRef.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!editingCard) return;
    setEditKind('answer_correction');
    form.setFieldsValue(formValuesFromPrompt(parsePromptSnapshot(editingCard.prompt_json)));
  }, [editingCard, form]);

  useEffect(() => {
    if (!lemma) {
      setProfile(null);
      setErr(null);
      return;
    }
    if (!isTauri()) {
      setErr('Word profile requires the Tauri shell.');
      setProfile(null);
      return;
    }
    void reload(lemma);
  }, [lemma, reload]);

  const onAddToSrs = useCallback(async () => {
    if (!lemma) return;
    setMutating(true);
    try {
      const out = await addToSrs(lemma);
      message.success(
        out.already_scheduled ? (
          <span>
            <strong>{lemma}</strong> is already in the review queue
          </span>
        ) : (
          <span>
            <strong>{lemma}</strong> added to the review queue
          </span>
        )
      );
      useWordStore.getState().setState(lemma, 'learning');
      void refreshDueCount();
      void refreshLearningCount();
      await reload(lemma);
    } catch (e) {
      message.error(`add_to_srs failed: ${e}`);
    } finally {
      setMutating(false);
    }
  }, [lemma, message, reload]);

  const onSetState = useCallback(
    async (state: 'known' | 'learning') => {
      if (!lemma) return;
      setMutating(true);
      try {
        await setWordStateIpc(lemma, state);
        useWordStore.getState().setState(lemma, state);
        void refreshLearningCount();
        message.success(
          <span>
            <strong>{lemma}</strong> → {state}
          </span>
        );
        await reload(lemma);
      } catch (e) {
        message.error(`set_word_state failed: ${e}`);
      } finally {
        setMutating(false);
      }
    },
    [lemma, message, reload]
  );

  const closePromptEditor = useCallback(() => {
    if (savingPrompt) return;
    setEditingCard(null);
  }, [savingPrompt]);

  const submitPromptEdit = useCallback(async () => {
    if (!lemma || !editingCard) return;
    const values = await form.validateFields();
    const currentPrompt = parsePromptSnapshot(editingCard.prompt_json);
    const prompt = promptFromForm(values, currentPrompt);
    if (editKind === 'focus_sense_replacement') {
      const confirmed = await modal.confirm({
        title: 'Replace this learning focus?',
        content:
          'Changing the focus sense starts a new learning epoch for this direction. Existing attempts stay in history and the next real first practice counts against the daily new/reconfirmation budget.',
        okText: 'Replace focus sense',
        cancelText: 'Cancel',
      });
      if (!confirmed) return;
    }
    const input: UpdateLearningCardPromptInput = {
      operation_id: operationId(),
      input_fingerprint: JSON.stringify({
        lemma,
        card_kind: editingCard.card_kind,
        expected_revision: editingCard.revision,
        expected_schedule_epoch: editingCard.schedule_epoch,
        edit_kind: editKind,
        prompt,
      }),
      lemma,
      card_kind: editingCard.card_kind,
      expected_revision: editingCard.revision,
      expected_schedule_epoch: editingCard.schedule_epoch,
      edit_kind: editKind,
      prompt,
      now_ms: Date.now(),
    };
    setSavingPrompt(true);
    try {
      const outcome = await updateLearningCardPrompt(input);
      message.success(
        outcome.replayed ? 'Learning prompt update was already saved.' : 'Learning prompt updated.'
      );
      setEditingCard(null);
      await reload(lemma);
    } catch (e) {
      const text = String(e);
      if (text.toLowerCase().includes('stale')) {
        message.warning('This card changed elsewhere; reloaded the latest prompt before saving.');
        await reload(lemma);
      } else {
        message.error(`update_learning_card_prompt failed: ${e}`);
      }
    } finally {
      setSavingPrompt(false);
    }
  }, [editKind, editingCard, form, lemma, message, modal, reload]);

  const groups = profile ? splitMaterials(profile.materials) : null;
  const stateTag = profile ? (STATE_TAG[profile.state] ?? STATE_TAG.unknown) : null;
  const srsCards = profile?.srs_cards.length
    ? profile.srs_cards
    : profile?.srs
      ? [profile.srs]
      : [];
  const reviews = profile?.recent_reviews ?? [];
  const attempts = profile?.recent_attempts ?? [];

  return (
    <Drawer
      title={lemma ? `Word profile · ${lemma}` : 'Word profile'}
      open={Boolean(lemma)}
      onClose={onClose}
      size={560}
      placement="right"
    >
      {err && <Text type="danger">{err}</Text>}
      {loading && !profile && !err && (
        <div style={{ textAlign: 'center', padding: 48 }}>
          <Spin />
        </div>
      )}

      {!loading && !err && lemma && !profile && (
        <Empty
          image={Empty.PRESENTED_IMAGE_SIMPLE}
          description={
            <span>
              WordBrain has not tracked <strong>{lemma}</strong> yet. Read it somewhere, look it up,
              or add it to the review queue to start its trail.
            </span>
          }
        >
          <div style={{ display: 'flex', gap: 8, justifyContent: 'center' }}>
            {onLookup && (
              <button type="button" className="btn ghost sm" onClick={() => onLookup(lemma)}>
                Look up
              </button>
            )}
            <button
              type="button"
              className="btn primary sm"
              disabled={mutating}
              onClick={onAddToSrs}
            >
              Add to review queue
            </button>
          </div>
        </Empty>
      )}

      {profile && (
        <div className="wpd">
          {/* Header: state, level, provenance. */}
          <div className="wpd-head">
            <div className="wpd-lemma serif">{profile.lemma}</div>
            <div className="wpd-chips">
              {stateTag && <Tag color={stateTag.color}>{stateTag.label}</Tag>}
              <span className="chip">practice uses {profile.usage_count}</span>
              {profile.freq_rank !== null && (
                <span className="chip">freq #{profile.freq_rank.toLocaleString()}</span>
              )}
              {profile.first_seen_at !== null && (
                <span className="chip">first met {formatRelative(profile.first_seen_at)}</span>
              )}
            </div>
            {profile.user_note && (
              <Paragraph type="secondary" style={{ fontSize: 13, margin: '8px 0 0' }}>
                “{profile.user_note}”
              </Paragraph>
            )}
          </div>

          <div className="wpd-actions">
            {onLookup && (
              <button
                type="button"
                className="btn ghost sm"
                onClick={() => onLookup(profile.lemma)}
              >
                Dictionary
              </button>
            )}
            {!profile.srs && profile.state !== 'known' && (
              <button
                type="button"
                className="btn primary sm"
                disabled={mutating}
                onClick={onAddToSrs}
              >
                Add to review queue
              </button>
            )}
            {profile.state !== 'known' && (
              <button
                type="button"
                className="btn ghost sm"
                disabled={mutating}
                onClick={() => onSetState('known')}
              >
                Mark known
              </button>
            )}
            {profile.state === 'known' && (
              <button
                type="button"
                className="btn ghost sm"
                disabled={mutating}
                onClick={() => onSetState('learning')}
              >
                Back to learning
              </button>
            )}
          </div>

          {/* Memory: live FSRS cards + recent reviews. */}
          <SectionTitle>Memory evidence</SectionTitle>
          {srsCards.length > 0 ? (
            <>
              <div className="wpd-card-list">
                {srsCards.map((card) => (
                  <div key={card.card_kind} className="wpd-evidence-card">
                    <div className="wpd-evidence-title">
                      <Text strong>{formatCardKind(card.card_kind)}</Text>
                      <Tag>rev {card.revision}</Tag>
                      <Tag>epoch {card.schedule_epoch}</Tag>
                      {card.enabled === false && <Tag>paused</Tag>}
                      {card.legacy_status && <Tag>{card.legacy_status}</Tag>}
                      <button
                        type="button"
                        className="btn ghost sm"
                        onClick={() => setEditingCard(card)}
                      >
                        Edit prompt
                      </button>
                    </div>
                    <PromptSummary card={card} />
                    <div className="wpd-chips">
                      <span className="chip">due {formatRelative(card.due)}</span>
                      <span className="chip">stability {card.stability.toFixed(1)}d</span>
                      <span className="chip">reps {card.reps}</span>
                      {card.lapses > 0 && <span className="chip">{card.lapses} lapses</span>}
                    </div>
                  </div>
                ))}
              </div>
              {reviews.length > 0 && (
                <div className="wpd-timeline">
                  {reviews.map((r, i) => {
                    const meta = RATING_META[r.rating] ?? { label: `#${r.rating}`, color: '#999' };
                    return (
                      <div key={i} className="wpd-review-row">
                        <span className="wpd-dot" style={{ background: meta.color }} />
                        <span className="wpd-review-label" style={{ color: meta.color }}>
                          {meta.label}
                        </span>
                        <span className="small dim">{formatRelative(r.reviewed_at)}</span>
                        <span className="small dim">
                          {formatCardKind(r.card_kind ?? 'meaning_recall')}
                        </span>
                        {r.new_stability !== null && (
                          <span className="mono small dim">
                            {(r.prev_stability ?? 0).toFixed(1)}d → {r.new_stability.toFixed(1)}d
                          </span>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </>
          ) : (
            <Text type="secondary" style={{ fontSize: 13 }}>
              No SRS card evidence yet{profile.state === 'known' ? ' — manually known.' : '.'}
            </Text>
          )}

          <SectionTitle>Practice evidence</SectionTitle>
          {attempts.length === 0 ? (
            <Text type="secondary" style={{ fontSize: 13 }}>
              Evidence insufficient: no independent practice attempts recorded yet.
            </Text>
          ) : (
            <div className="wpd-timeline">
              {attempts.map((attempt, i) => (
                <div key={`${attempt.occurred_at}-${i}`} className="wpd-review-row">
                  <span
                    className="wpd-dot"
                    style={{ background: attempt.assisted ? '#b48f5a' : '#5a8a9a' }}
                  />
                  <span className="wpd-review-label">
                    {attempt.rating === null ? attempt.outcome : `rating ${attempt.rating}`}
                  </span>
                  <span className="small dim">{formatRelative(attempt.occurred_at)}</span>
                  <span className="small dim">
                    {formatCardKind(attempt.card_kind ?? 'meaning_recall')}
                  </span>
                  <span className="small dim">
                    {attempt.assisted || attempt.revealed_before_answer
                      ? 'assisted'
                      : 'independent'}
                  </span>
                </div>
              ))}
            </div>
          )}

          {/* Encounters: documents where the word was met. */}
          <SectionTitle>Where you met it · {groups!.docs.length}</SectionTitle>
          {groups!.docs.length === 0 ? (
            <Text type="secondary" style={{ fontSize: 13 }}>
              No saved document mentions “{profile.lemma}” yet.
            </Text>
          ) : (
            <List
              size="small"
              dataSource={groups!.docs}
              renderItem={(m) => (
                <MaterialRow key={m.material_id} m={m} onOpen={onOpenMaterial} clickable />
              )}
            />
          )}

          {/* Practice trail: AI stories + writing submissions. */}
          {(groups!.stories.length > 0 ||
            groups!.writing.length > 0 ||
            profile.story_uses > 0 ||
            profile.writing_uses > 0) && (
            <>
              <SectionTitle>
                Practice trail · {groups!.stories.length + groups!.writing.length}
              </SectionTitle>
              {groups!.stories.length > 0 && (
                <List
                  size="small"
                  dataSource={groups!.stories}
                  renderItem={(m) => (
                    <MaterialRow
                      key={m.material_id}
                      m={m}
                      onOpen={onOpenMaterial}
                      clickable
                      tag="story"
                    />
                  )}
                />
              )}
              {groups!.writing.length > 0 && (
                <List
                  size="small"
                  dataSource={groups!.writing}
                  renderItem={(m) => (
                    <MaterialRow key={m.material_id} m={m} tag="writing" clickable={false} />
                  )}
                />
              )}
            </>
          )}

          {/* Trail stats footer. */}
          <SectionTitle>Trail</SectionTitle>
          <div className="wpd-chips">
            <span className="chip">seen in {profile.materials.length} materials</span>
            <span className="chip">{profile.exposure_count} exposures</span>
            {profile.lookup ? (
              <span className="chip">
                looked up {profile.lookup.lookup_count}× · last{' '}
                {formatRelative(profile.lookup.last_looked_up_at)}
              </span>
            ) : (
              <span className="chip">never looked up</span>
            )}
            <span className="chip">story uses {profile.story_uses}</span>
            <span className="chip">writing uses {profile.writing_uses}</span>
          </div>
        </div>
      )}

      <Modal
        title={editingCard ? `Edit ${formatCardKind(editingCard.card_kind)} prompt` : 'Edit prompt'}
        open={Boolean(editingCard)}
        onCancel={closePromptEditor}
        onOk={() => void submitPromptEdit()}
        confirmLoading={savingPrompt}
        okText={editKind === 'focus_sense_replacement' ? 'Review replacement' : 'Save correction'}
      >
        <Text type="secondary" style={{ fontSize: 12 }}>
          Spelling, gloss, and accepted-answer corrections keep the current due date and epoch.
          Focus replacement starts a new epoch after explicit confirmation.
        </Text>
        <Radio.Group
          value={editKind}
          onChange={(event) => setEditKind(event.target.value)}
          style={{ margin: '12px 0' }}
        >
          <Radio.Button value="answer_correction">Correction</Radio.Button>
          <Radio.Button value="focus_sense_replacement">Replace focus</Radio.Button>
        </Radio.Group>
        <Form form={form} layout="vertical">
          <Form.Item
            name="focus_sense"
            label="Focus sense"
            rules={[{ required: true, whitespace: true, message: 'Focus sense is required.' }]}
          >
            <Input />
          </Form.Item>
          <Form.Item name="gloss" label="Gloss / answer text">
            <Input.TextArea autoSize={{ minRows: 2, maxRows: 4 }} />
          </Form.Item>
          <Form.Item name="accepted_forms" label="Accepted forms">
            <Input placeholder="comma-separated accepted spellings/forms" />
          </Form.Item>
          <Form.Item name="part_of_speech" label="Part of speech">
            <Input />
          </Form.Item>
          <Form.Item name="context" label="Context">
            <Input.TextArea autoSize={{ minRows: 2, maxRows: 3 }} />
          </Form.Item>
          <Form.Item name="provenance" label="Provenance">
            <Input />
          </Form.Item>
        </Form>
      </Modal>

      <style>{`
        .wpd { display: flex; flex-direction: column; gap: 6px; }
        .wpd-lemma { font-size: 40px; line-height: 1.1; letter-spacing: -0.02em; }
        .wpd-chips { display: flex; gap: 6px; flex-wrap: wrap; align-items: center; margin-top: 8px; }
        .wpd-actions { display: flex; gap: 8px; flex-wrap: wrap; margin: 12px 0 4px; }
        .wpd-section {
          margin: 18px 0 6px; font-size: 11px; letter-spacing: 0.08em;
          text-transform: uppercase; color: var(--ink-3, #888);
        }
        .wpd-timeline { display: flex; flex-direction: column; gap: 4px; margin-top: 10px; }
        .wpd-card-list { display: flex; flex-direction: column; gap: 8px; margin-top: 8px; }
        .wpd-evidence-card { border: 1px solid var(--rule); border-radius: 10px; padding: 8px; }
        .wpd-evidence-title { display: flex; gap: 6px; align-items: center; flex-wrap: wrap; }
        .wpd-review-row { display: flex; align-items: center; gap: 8px; font-size: 13px; }
        .wpd-dot { width: 8px; height: 8px; border-radius: 999px; flex: none; }
        .wpd-review-label { min-width: 44px; font-weight: 600; font-size: 12px; }
        .wpd-prompt-summary { margin-top: 6px; font-size: 12px; color: var(--ink-3, #777); }
      `}</style>
    </Drawer>
  );
}

function PromptSummary({ card }: { card: SrsSnapshotIpc }) {
  const prompt = useMemo(() => parsePromptSnapshot(card.prompt_json), [card.prompt_json]);
  return (
    <div className="wpd-prompt-summary">
      <div>Focus: {prompt.focus_sense || 'not set'}</div>
      {prompt.gloss && <div>Gloss: {prompt.gloss}</div>}
      {prompt.accepted_forms.length > 0 && <div>Accepted: {prompt.accepted_forms.join(', ')}</div>}
    </div>
  );
}

function parsePromptSnapshot(raw: string): ParsedPromptSnapshot {
  try {
    const value = JSON.parse(raw) as Record<string, unknown>;
    return {
      focus_sense: stringValue(value.focus_sense),
      gloss: nullableString(value.gloss),
      part_of_speech: nullableString(value.part_of_speech),
      accepted_forms: stringArray(value.accepted_forms),
      context: nullableString(value.context),
      provenance: nullableString(value.provenance),
      snapshot: value.snapshot,
    };
  } catch {
    return {
      focus_sense: '',
      gloss: null,
      part_of_speech: null,
      accepted_forms: [],
      context: null,
      provenance: null,
    };
  }
}

function formValuesFromPrompt(prompt: ParsedPromptSnapshot): PromptFormValues {
  return {
    focus_sense: prompt.focus_sense,
    gloss: prompt.gloss ?? '',
    part_of_speech: prompt.part_of_speech ?? '',
    accepted_forms: prompt.accepted_forms.join(', '),
    context: prompt.context ?? '',
    provenance: prompt.provenance ?? '',
  };
}

function promptFromForm(values: PromptFormValues, current: ParsedPromptSnapshot) {
  return {
    focus_sense: values.focus_sense.trim(),
    gloss: emptyToNull(values.gloss),
    part_of_speech: emptyToNull(values.part_of_speech),
    accepted_forms: values.accepted_forms
      .split(',')
      .map((item) => item.trim())
      .filter(Boolean),
    context: emptyToNull(values.context),
    provenance: emptyToNull(values.provenance),
    snapshot: current.snapshot,
  };
}

function stringValue(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

function nullableString(value: unknown): string | null {
  return typeof value === 'string' && value.trim() ? value : null;
}

function stringArray(value: unknown): string[] {
  return Array.isArray(value)
    ? value.filter((item): item is string => typeof item === 'string')
    : [];
}

function emptyToNull(value: string): string | null {
  const trimmed = value.trim();
  return trimmed ? trimmed : null;
}

function operationId(): string {
  return globalThis.crypto?.randomUUID?.() ?? `prompt-edit-${Date.now()}`;
}

function SectionTitle({ children }: { children: React.ReactNode }) {
  return <div className="wpd-section">{children}</div>;
}

function formatCardKind(kind: string): string {
  return kind === 'form_recall' ? 'form recall' : 'meaning recall';
}

function MaterialRow({
  m,
  onOpen,
  clickable,
  tag,
}: {
  m: MaterialForWord;
  onOpen?: (m: MaterialForWord) => void;
  clickable: boolean;
  tag?: string;
}) {
  const openable = clickable && Boolean(onOpen);
  return (
    <List.Item
      onClick={openable ? () => onOpen!(m) : undefined}
      style={{ cursor: openable ? 'pointer' : 'default', alignItems: 'flex-start' }}
    >
      <List.Item.Meta
        title={
          <div style={{ display: 'flex', gap: 8, alignItems: 'baseline', flexWrap: 'wrap' }}>
            <Text strong style={{ fontSize: 13 }}>
              {m.title}
            </Text>
            {tag && <Tag color={tag === 'story' ? 'purple' : 'cyan'}>{tag}</Tag>}
            <Tag color="blue">{m.occurrence_count}×</Tag>
            <Text type="secondary" style={{ fontSize: 12 }}>
              {formatRelative(m.created_at)}
            </Text>
          </div>
        }
        description={
          m.sentence_preview ? (
            <Paragraph type="secondary" style={{ fontSize: 12, margin: 0, whiteSpace: 'pre-wrap' }}>
              “{m.sentence_preview}”
            </Paragraph>
          ) : null
        }
      />
    </List.Item>
  );
}

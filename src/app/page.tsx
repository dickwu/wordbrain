'use client';

import { useCallback, useEffect, useMemo, useState } from 'react';
import type { ComponentProps } from 'react';
import { App as AntApp } from 'antd';
import { DatabaseGate } from '@/app/components/common/DatabaseGate';
import { ReaderPane } from '@/app/components/reader/ReaderPane';
import {
  MaterialImportModal,
  type ImportedEpub,
  type ImportedFile,
} from '@/app/components/reader/MaterialImportModal';
import { EpubChapterPicker } from '@/app/components/reader/EpubChapterPicker';
import { SettingsView } from '@/app/components/settings/SettingsView';
import { StatusBar } from '@/app/components/common/StatusBar';
import { LibraryView } from '@/app/components/library/LibraryView';
import { WordProfileDrawer } from '@/app/components/words/WordProfileDrawer';
import { DictionaryFloat } from '@/app/components/dictionary/DictionaryFloat';
import { SearchHistoryView } from '@/app/components/dictionary/SearchHistoryView';
import {
  LearningCaptureContext,
  WordLookupModal,
  type LearningCaptureInput,
} from '@/app/components/dictionary/WordLookupModal';
import { NetworkView } from '@/app/components/network/NetworkView';
import { WordsView } from '@/app/components/words/WordsView';
import { LearningView } from '@/app/components/learning/LearningView';
import { useDailyLearning } from '@/app/components/learning/useDailyLearning';
import { ReviewSession } from '@/app/components/srs/ReviewSession';
import { StoryView } from '@/app/components/story/StoryView';
import { WritingView } from '@/app/components/writing/WritingView';
import { AppSidebar, type ViewId } from '@/app/components/shell/AppSidebar';
import { AppToolbar } from '@/app/components/shell/AppToolbar';
import { Icons } from '@/app/components/shell/Icons';
import { useUsageStore } from '@/app/stores/usageStore';
import { recentPracticeWordsIpc } from '@/app/lib/ipc';
import { useWordStore, hydrateFromDb } from '@/app/stores/wordStore';
import { useSettingsStore } from '@/app/stores/settingsStore';
import { refreshDueCount, useSrsStore } from '@/app/stores/srsStore';
import { refreshLearningCount, useLearningStore } from '@/app/stores/learningStore';
import {
  FirstLaunchWizard,
  needsFirstLaunchWizard,
} from '@/app/components/onboarding/FirstLaunchWizard';
import {
  isTauri,
  listChildMaterials,
  listMaterials,
  loadMaterial,
  recordMaterialClose,
  saveMaterial,
  type EpubChapter,
  type MaterialForWord,
  type MaterialSummary,
} from '@/app/lib/ipc';
import { buildMaterialInput, deriveTitle } from '@/app/lib/material-builder';
import { saveEpubWithChapters } from '@/app/lib/epub-import';

const DEMO_TEXT = `Curiosity is the engine of every vocabulary you will ever own. Pick up a book, notice the words that snag your attention, and start turning strangers into acquaintances one sentence at a time. The network grows whether you are watching it or not.`;

const VIEW_LABELS: Record<ViewId, string> = {
  reader: 'Reader',
  library: 'Library',
  learning: 'Learning',
  review: 'Review',
  story: 'Story',
  writing: 'Writing',
  words: 'Words',
  network: 'Network',
  searches: 'Searches',
  settings: 'Settings',
};

export default function Home() {
  return (
    <DatabaseGate>
      <ReadyHome />
    </DatabaseGate>
  );
}

function ReadyHome() {
  const { message } = AntApp.useApp();
  const [importOpen, setImportOpen] = useState(false);
  const [historyLookup, setHistoryLookup] = useState<{ word: string; nonce: number } | null>(null);
  const [readerSeed, setReaderSeed] = useState<string>(DEMO_TEXT);
  const [activeMaterialId, setActiveMaterialId] = useState<number | null>(null);
  // v0.3 Fri-night: learning-first repositioning — default landing is the Learning
  // view, not the Reader. See ~/.gstack/projects/dickwu-wordbrain/.../design-*.md.
  const [view, setView] = useState<ViewId>('learning');
  const [wordDrawerLemma, setWordDrawerLemma] = useState<string | null>(null);
  const [storyToOpen, setStoryToOpen] = useState<number | null>(null);
  const [libraryRefresh, setLibraryRefresh] = useState(0);
  const [storyUnread, setStoryUnread] = useState(0);
  const [writingHint, setWritingHint] = useState<string | null>(null);
  const knownCount = useWordStore((s) => s.known.size);
  const hydrated = useWordStore((s) => s.hydrated);
  const dueCount = useSrsStore((s) => s.dueCount);
  const learningCount = useLearningStore((s) => s.learningCount);
  const [wizardOpen, setWizardOpen] = useState(false);
  const dailyLearning = useDailyLearning();

  // EPUB chapter-picker state. `activeBookId` is the `materials.id` of the
  // parent book row; `pickerChapters` is either the freshly-parsed in-memory
  // list (new drops) or the saved-summary list fetched from SQLite (re-opening
  // from the library). The picker prefers the in-memory list if present.
  const [pickerOpen, setPickerOpen] = useState(false);
  const [pickerBookTitle, setPickerBookTitle] = useState('');
  const [pickerChapters, setPickerChapters] = useState<EpubChapter[] | null>(null);
  const [pickerSaved, setPickerSaved] = useState<MaterialSummary[] | null>(null);
  const [, setActiveBookId] = useState<number | null>(null);

  // Hydrate known-set from the DB on first mount; show the first-launch wizard
  // if the user has never picked a cutoff.
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        await useSettingsStore.getState().hydrate();
        if (isTauri() && (await needsFirstLaunchWizard())) {
          if (!cancelled) setWizardOpen(true);
          return;
        }
        await hydrateFromDb();
        void refreshDueCount();
        void refreshLearningCount();
      } catch (err) {
        console.warn('[wordbrain] startup hydrate skipped', err);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  // Poll for due-count + story-unread so the sidebar badges stay live without
  // us having to wire each mutation site up to call refresh on its own.
  useEffect(() => {
    if (!isTauri()) return;
    const tick = async () => {
      try {
        const rows = await listMaterials();
        setStoryUnread(
          rows.filter((m) => m.source_kind === 'ai_story' && m.read_at === null).length
        );
      } catch (err) {
        console.warn('[wordbrain] story badge listMaterials failed', err);
      }
      void refreshDueCount();
      void refreshLearningCount();
    };
    void tick();
    const id = window.setInterval(() => void tick(), 30_000);
    return () => window.clearInterval(id);
  }, [libraryRefresh]);

  // Compute the writing-hint label for the sidebar tooltip — lowest-level
  // recent practice word, so the user knows what they would be drilling.
  useEffect(() => {
    let cancelled = false;
    (async () => {
      if (!isTauri()) return;
      try {
        const rows = await recentPracticeWordsIpc(14, 50);
        if (cancelled || rows.length === 0) {
          setWritingHint(null);
          return;
        }
        const lowest = rows[0];
        setWritingHint(`next: ${lowest.lemma}`);
        useUsageStore.getState().setMany(rows.map((r) => [r.id, r.usageCount] as const));
      } catch {
        if (!cancelled) setWritingHint(null);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  // Reading records exposure independently of the user's word classification.
  const recordReading = useCallback(
    async (materialId: number) => {
      if (!isTauri()) return;
      try {
        await recordMaterialClose(materialId);
        setLibraryRefresh((n) => n + 1);
      } catch (err) {
        message.error(`Reading progress was not saved: ${err}`);
      }
    },
    [message]
  );

  const saveReaderCopy = useCallback<NonNullable<ComponentProps<typeof ReaderPane>['onSaveCopy']>>(
    async (raw, tiptapJson) => {
      try {
        await saveMaterial(buildMaterialInput({ raw, title: deriveTitle(raw), tiptapJson }));
        setLibraryRefresh((n) => n + 1);
        message.success('Saved a copy to Library.');
        return true;
      } catch (err) {
        message.error(`Could not save copy: ${err}`);
        return false;
      }
    },
    [message]
  );

  const onImportSubmit = useCallback(
    async (raw: string) => {
      setActiveMaterialId(null);
      setReaderSeed(raw);
      setImportOpen(false);
      if (!isTauri()) {
        message.success(`Loaded ${raw.length.toLocaleString()} chars into reader`);
        return;
      }
      try {
        const input = buildMaterialInput({ title: deriveTitle(raw), raw });
        const out = await saveMaterial(input);
        setActiveMaterialId(out.material_id);
        setLibraryRefresh((n) => n + 1);
        message.success(
          `Saved ${out.unique_tokens.toLocaleString()} unique words (${out.unknown_count_at_import} unknown).`
        );
      } catch (err) {
        message.error(`save_material failed: ${err}`);
      }
    },
    [message]
  );

  const onFilePicked = useCallback(
    async (payload: ImportedFile) => {
      setImportOpen(false);
      setActiveMaterialId(null);
      setReaderSeed(payload.text);
      if (!isTauri()) {
        message.success(`Loaded ${payload.suggestedTitle} into reader`);
        return;
      }
      try {
        const input = buildMaterialInput({
          title: payload.suggestedTitle || deriveTitle(payload.text),
          raw: payload.text,
          sourceKind: 'file',
          originPath: payload.originPath,
        });
        const out = await saveMaterial(input);
        setActiveMaterialId(out.material_id);
        setLibraryRefresh((n) => n + 1);
        message.success(
          `Imported "${payload.suggestedTitle}" · ${out.unique_tokens.toLocaleString()} unique words (${out.unknown_count_at_import} unknown).`
        );
      } catch (err) {
        message.error(`save_material failed: ${err}`);
      }
    },
    [message]
  );

  const onEpubPicked = useCallback(
    async (payload: ImportedEpub) => {
      setImportOpen(false);
      if (!isTauri()) {
        message.info('EPUB import requires the Tauri shell.');
        return;
      }
      const { chapters, suggestedTitle, originPath } = payload;
      if (chapters.length === 0) {
        message.error('EPUB contained no chapters.');
        return;
      }
      try {
        const result = await saveEpubWithChapters({ chapters, suggestedTitle, originPath });
        setActiveBookId(result.bookId);
        setPickerBookTitle(suggestedTitle);
        setPickerChapters(result.pickerChapters);
        setPickerSaved(result.savedChapters);
        setPickerOpen(result.pickerChapters.length > 0 || result.savedChapters.length > 0);
        setLibraryRefresh((n) => n + 1);
        if (result.failedChapters.length > 0) {
          const failed = result.failedChapters
            .slice(0, 3)
            .map((chapter) => `chapter ${chapter.index + 1} (${chapter.title})`)
            .join(', ');
          message.warning(
            `Imported "${suggestedTitle}" with ${result.pickerChapters.length}/${chapters.length} chapters saved; failed ${failed}.`
          );
        } else {
          message.success(
            `Imported "${suggestedTitle}" · ${chapters.length} chapter${chapters.length === 1 ? '' : 's'}.`
          );
        }
      } catch (err) {
        message.error(`EPUB import failed: ${err}`);
      }
    },
    [message]
  );

  const onOpenPickerChapter = useCallback(
    async (index: number) => {
      try {
        if (pickerChapters && pickerChapters[index]) {
          setReaderSeed(pickerChapters[index].raw_text);
          const savedRow = pickerSaved?.[index];
          setActiveMaterialId(savedRow?.id ?? null);
          setView('reader');
          setPickerOpen(false);
          return;
        }
        if (pickerSaved && pickerSaved[index]) {
          const row = pickerSaved[index];
          const full = await loadMaterial(row.id);
          if (!full) {
            message.error('Chapter not found.');
            return;
          }
          setReaderSeed(full.raw_text);
          setActiveMaterialId(full.id);
          setView('reader');
          setPickerOpen(false);
        }
      } catch (err) {
        message.error(`Open chapter failed: ${err}`);
      }
    },
    [message, pickerChapters, pickerSaved]
  );

  const onOpenFromLibrary = useCallback(
    async (mat: MaterialSummary) => {
      try {
        if (mat.source_kind === 'epub') {
          const saved = await listChildMaterials(mat.id);
          setActiveBookId(mat.id);
          setPickerBookTitle(mat.title);
          setPickerChapters(null);
          setPickerSaved(saved);
          setPickerOpen(true);
          return;
        }
        const full = await loadMaterial(mat.id);
        if (!full) {
          message.error('Material not found');
          return;
        }
        setReaderSeed(full.raw_text);
        setActiveMaterialId(mat.id);
        setView('reader');
      } catch (err) {
        message.error(`open material failed: ${err}`);
      }
    },
    [message]
  );

  // Open a saved material in the Reader by id (loads the full body first so
  // the pane never shows stale text against a fresh material id).
  const openMaterialById = useCallback(
    async (materialId: number) => {
      try {
        const full = await loadMaterial(materialId);
        if (!full) {
          message.error('Material not found');
          return;
        }
        setReaderSeed(full.raw_text);
        setActiveMaterialId(materialId);
        setView('reader');
      } catch (err) {
        message.error(`open material failed: ${err}`);
      }
    },
    [message]
  );

  // Profile-drawer clicks route by source kind: AI stories reopen in the
  // Story surface (cloze + MCQ intact); documents open in the Reader.
  const onOpenMaterialFromDrawer = useCallback(
    (m: MaterialForWord) => {
      setWordDrawerLemma(null);
      if (m.source_kind === 'ai_story') {
        setStoryToOpen(m.material_id);
        setView('story');
        return;
      }
      void openMaterialById(m.material_id);
    },
    [openMaterialById]
  );

  const toolbarRight = useMemo(() => {
    switch (view) {
      case 'reader':
        return (
          <>
            <button
              type="button"
              className="btn ghost sm"
              onClick={() => {
                const selection = window.getSelection?.()?.toString().trim().toLowerCase();
                if (!selection) return;
                setWordDrawerLemma(selection.split(/\s+/)[0] ?? selection);
              }}
            >
              <Icons.Search size={12} /> Related docs
            </button>
            <button type="button" className="btn primary sm" onClick={() => setImportOpen(true)}>
              <Icons.Plus size={12} /> Paste material
            </button>
          </>
        );
      case 'library':
        return (
          <button type="button" className="btn primary sm" onClick={() => setImportOpen(true)}>
            <Icons.Plus size={12} /> Import
          </button>
        );
      default:
        return null;
    }
  }, [view]);

  const startDailySession = useCallback(
    async (budgetMinutes: 5 | 10 | 15) => {
      await dailyLearning.start(budgetMinutes);
      setView('review');
    },
    [dailyLearning]
  );

  const continueDailySession = useCallback(async () => {
    const resumed = await dailyLearning.resume();
    if (resumed) setView('review');
  }, [dailyLearning]);

  const captureLearningTarget = useCallback(
    async (input: LearningCaptureInput) => {
      const outcome = await dailyLearning.captureTarget(input);
      void refreshDueCount();
      void refreshLearningCount();
      return outcome;
    },
    [dailyLearning]
  );

  const renderLearningView = () => (
    <LearningView
      onNavigate={setView}
      onOpenMaterial={(id) => void openMaterialById(id)}
      onDrillLemma={setWordDrawerLemma}
      dailyPlan={dailyLearning.dailyPlan}
      dailyPlanLoading={dailyLearning.loading}
      dailyPlanError={dailyLearning.error}
      onStartDailySession={startDailySession}
      onContinueDailySession={continueDailySession}
      onPauseDailySession={dailyLearning.pause}
    />
  );

  const renderView = () => {
    switch (view) {
      case 'reader':
        return (
          <ReaderView
            initialContent={readerSeed}
            materialId={activeMaterialId}
            onRead={recordReading}
            onRestoreScratch={(source) => {
              setActiveMaterialId(null);
              setReaderSeed(source);
            }}
            onSaveCopy={isTauri() ? saveReaderCopy : undefined}
            onDrillLemma={setWordDrawerLemma}
          />
        );
      case 'learning':
        return renderLearningView();
      case 'review':
        if (dailyLearning.loading || !dailyLearning.dailySession) return renderLearningView();
        return (
          <ReviewSession
            onDrillLemma={setWordDrawerLemma}
            dailySession={dailyLearning.dailySession}
            dailyError={dailyLearning.error}
            submittingDailyAttempt={dailyLearning.submitting}
            onSubmitDailyAttempt={dailyLearning.submitAttempt}
            onSkipDailyItem={dailyLearning.skipAttempt}
            onPauseDailySession={dailyLearning.pause}
            onRevealDailyItem={dailyLearning.revealItem}
            onEnableFormRecall={dailyLearning.enableFormRecallForItem}
          />
        );
      case 'story':
        return (
          <StoryView
            onDrillLemma={setWordDrawerLemma}
            openStoryId={storyToOpen}
            onOpenStoryConsumed={() => setStoryToOpen(null)}
          />
        );
      case 'writing':
        return <WritingView />;
      case 'network':
        return (
          <NetworkView
            refreshKey={libraryRefresh}
            onOpenMaterial={(id) => void openMaterialById(id)}
          />
        );
      case 'words':
        return (
          <WordsView onSwitchToReader={() => setView('reader')} onDrillLemma={setWordDrawerLemma} />
        );
      case 'searches':
        return (
          <SearchHistoryView onSearch={(word) => setHistoryLookup({ word, nonce: Date.now() })} />
        );
      case 'settings':
        return <SettingsView />;
      case 'library':
      default:
        return <LibraryView refreshKey={libraryRefresh} onOpen={onOpenFromLibrary} />;
    }
  };

  return (
    <LearningCaptureContext.Provider value={captureLearningTarget}>
      <div className="app-shell">
        <div className="app-body">
          <AppSidebar
            view={view}
            onChange={setView}
            knownCount={knownCount}
            learningCount={learningCount}
            dueCount={dueCount}
            storyUnread={storyUnread}
            hydrated={hydrated}
            writingHint={writingHint}
          />
          <div className="main">
            <AppToolbar crumbs={['WordBrain', VIEW_LABELS[view]]} right={toolbarRight} />
            <div className="view">{renderView()}</div>
            <StatusBar />
          </div>
        </div>

        <WordProfileDrawer
          lemma={wordDrawerLemma}
          onClose={() => setWordDrawerLemma(null)}
          onOpenMaterial={onOpenMaterialFromDrawer}
          onLookup={(word) => setHistoryLookup({ word, nonce: Date.now() })}
        />

        {historyLookup && (
          <WordLookupModal
            key={`${historyLookup.word}-${historyLookup.nonce}`}
            visible={true}
            initialQuery={historyLookup.word}
            autoSearch={true}
            onClose={() => setHistoryLookup(null)}
            onOpenSettings={() => setView('settings')}
            onShowLinked={setWordDrawerLemma}
          />
        )}

        <MaterialImportModal
          open={importOpen}
          onCancel={() => setImportOpen(false)}
          onSubmit={onImportSubmit}
          onFilePicked={onFilePicked}
          onEpubPicked={onEpubPicked}
        />

        <EpubChapterPicker
          open={pickerOpen}
          bookTitle={pickerBookTitle}
          chapters={pickerChapters}
          savedChapters={pickerSaved}
          onClose={() => setPickerOpen(false)}
          onOpenChapter={onOpenPickerChapter}
        />

        <FirstLaunchWizard
          open={wizardOpen}
          onFinish={async () => {
            setWizardOpen(false);
            await hydrateFromDb();
          }}
        />

        <DictionaryFloat
          onOpenSettings={() => setView('settings')}
          onShowLinked={setWordDrawerLemma}
        />
      </div>
    </LearningCaptureContext.Provider>
  );
}

/**
 * Reader view shell — editorial header (eyebrow / serif title / sub) wrapping
 * the existing Tiptap-backed `ReaderPane`. The pane itself keeps its in-place
 * decorations and word-card popover.
 */
function ReaderView(props: ComponentProps<typeof ReaderPane>) {
  return (
    <div className="page" style={{ maxWidth: 1080 }}>
      <div className="page-header">
        <div>
          <div className="page-eyebrow">Reading · current</div>
          <h1 className="page-title">
            Reader<em>.</em>
          </h1>
          <p className="page-sub">
            Unknown and learning words have distinct highlights. Click a word to look it up or
            choose how you want to practice it.
          </p>
        </div>
      </div>
      <ReaderPane {...props} />
    </div>
  );
}

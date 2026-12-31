import { invoke } from '@tauri-apps/api/core';
import type {
  LearningActivity,
  LearningItemStatus,
  LearningPlanItem,
  LearningSessionPlan,
  PracticeOutcome,
} from './learning';
import type { CardKind, PersistedCard, RatingPreview, SchedulingUpdate, SrsRating } from './srs';

export type LearningOperationKind =
  | 'create_session'
  | 'add_learning_card'
  | 'session_event'
  | 'submit_review'
  | 'record_attempt'
  | 'story_generate'
  | 'story_answer'
  | 'writing_submit'
  | 'writing_feedback';

export type LearningOperationStatus = 'pending' | 'completed' | 'failed';

export interface StartLearningSessionInput {
  operation_id: string;
  timezone: string;
  now_ms: number;
  session_minutes?: number | null;
  daily_new_limit?: number | null;
  learning_day?: string | null;
  form_recall_enabled?: boolean | null;
}

export interface AddLearningCardInput {
  scheduler_version: string;
  operation_id: string;
  input_fingerprint: string;
  lemma: string;
  card_kind?: CardKind;
  prompt: {
    prompt_version: number;
    card_revision: number;
    focus_sense: string | null;
    gloss: string;
    part_of_speech: string | null;
    accepted_forms: string[];
    context: string | null;
    provenance: string | null;
  };
  now_ms: number;
}

export interface AddLearningCardOutcome {
  word_state?: 'known' | 'learning' | 'unknown' | null;
  word_id: number;
  card_kind: CardKind;
  revision: number;
  schedule_epoch: number;
  already_scheduled: boolean;
  operation_status: LearningOperationStatus;
}

export interface ResumeLearningSessionInput {
  learning_day: string;
  session_id?: string | null;
  timezone: string;
  now_ms: number;
}

export interface PauseLearningSessionInput {
  operation_id: string;
  input_fingerprint: string;
  session_id: string;
  now_ms: number;
}

export interface CaptureLearningTargetInput {
  scheduler_version: string;
  operation_id: string;
  input_fingerprint: string;
  lemma: string;
  surface: string;
  focus_sense: string;
  accepted_forms: string[];
  dictionary_slug: string | null;
  dictionary_name: string | null;
  entry_headword: string | null;
  prompt_snapshot: {
    query: string;
    html: string | null;
    text: string | null;
  };
  now_ms: number;
}

export interface SubmitReviewInput {
  operation_id: string;
  input_fingerprint: string;
  session_id: string;
  item_id: string;
  attempt_id: string;
  word_id: number;
  card_kind: CardKind;
  activity: 'meaning_recall' | 'form_recall';
  rating: SrsRating;
  expected_revision: number;
  update: SchedulingUpdate;
  reviewed_at: number;
  scheduler_version: string;
  params_json: string;
  timezone?: string | null;
  learning_day?: string | null;
  duration_ms?: number | null;
  answer?: string | null;
}

export interface RecordPracticeAttemptInput {
  operation_id: string;
  input_fingerprint: string;
  session_id?: string | null;
  item_id?: string | null;
  attempt_id: string;
  word_id: number;
  card_kind?: CardKind | null;
  activity: LearningActivity;
  outcome: PracticeOutcome;
  assisted: boolean;
  revealed_before_answer: boolean;
  answer?: string | null;
  feedback_source?: string | null;
  feedback_json?: string | null;
  occurred_at: number;
  duration_ms?: number | null;
  material_id?: number | null;
}

export interface SubmitReviewOutcome {
  status: 'applied' | 'replayed' | 'stale_revision';
  session: LearningSessionPlan | null;
  item: LearningPlanItem | null;
  current_card: PersistedCard | null;
  new_revision: number | null;
  operation_status: LearningOperationStatus;
}

export interface RecordPracticeAttemptOutcome {
  status: 'recorded' | 'replayed';
  attempt_id: string;
  operation_status: LearningOperationStatus;
}

export interface SessionItemEventInput {
  operation_id: string;
  input_fingerprint: string;
  session_id: string;
  item_id: string;
  event: 'pause' | 'resume' | 'skip' | 'reveal';
  occurred_at: number;
}

export interface SessionItemEventOutcome {
  status: 'recorded' | 'replayed';
  session: LearningSessionPlan | null;
  operation_status: LearningOperationStatus;
}

export async function startLearningSession(
  input: StartLearningSessionInput
): Promise<LearningSessionPlan> {
  return invoke<LearningSessionPlan>('start_learning_session', { input });
}

export async function resumeLearningSession(
  input: ResumeLearningSessionInput
): Promise<LearningSessionPlan | null> {
  return invoke<LearningSessionPlan | null>('resume_learning_session', { input });
}

export async function pauseLearningSession(
  input: PauseLearningSessionInput
): Promise<LearningSessionPlan> {
  return invoke<LearningSessionPlan>('pause_learning_session', { input });
}

export async function captureLearningTarget(
  input: CaptureLearningTargetInput
): Promise<AddLearningCardOutcome> {
  return invoke<AddLearningCardOutcome>('capture_learning_target', { input });
}

export async function addLearningCard(
  input: AddLearningCardInput
): Promise<AddLearningCardOutcome> {
  return invoke<AddLearningCardOutcome>('add_learning_card', { input });
}

export async function recordSessionItemEvent(
  input: SessionItemEventInput
): Promise<SessionItemEventOutcome> {
  return invoke<SessionItemEventOutcome>('record_session_item_event', { input });
}

export async function submitLearningReview(input: SubmitReviewInput): Promise<SubmitReviewOutcome> {
  return invoke<SubmitReviewOutcome>('submit_learning_review', { input });
}

export async function recordPracticeAttempt(
  input: RecordPracticeAttemptInput
): Promise<RecordPracticeAttemptOutcome> {
  return invoke<RecordPracticeAttemptOutcome>('record_practice_attempt', { input });
}

export type {
  CardKind,
  LearningActivity,
  LearningItemStatus,
  LearningPlanItem,
  LearningSessionPlan,
  PersistedCard,
  PracticeOutcome,
  RatingPreview,
  SchedulingUpdate,
  SrsRating,
};

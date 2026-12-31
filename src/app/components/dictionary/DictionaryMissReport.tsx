'use client';

import { useState } from 'react';
import { App as AntApp, Button, Input, Popover, Radio, Space, Typography } from 'antd';
import { FlagOutlined } from '@ant-design/icons';
import { reportDictionaryMiss, type DictionaryMissKind } from '@/app/lib/dict';

const { Text } = Typography;

type ReportChoice = Extract<DictionaryMissKind, 'not_found' | 'wrong_result' | 'bad_render'>;

export interface DictionaryMissReportProps {
  /** What the user searched for. */
  query: string;
  /** Dictionary scope of the lookup, or null when searching all dictionaries. */
  dictionarySlug: string | null;
  /** `lookup_key`s the API returned, in result order. */
  returned: string[];
  /** The lookup returned no entries: offer to report the missing word. */
  missing?: boolean;
}

/**
 * Small "Report a problem" control for the dictionary lookup result view.
 * Lets the user flag a wrong result (optionally naming the word they meant)
 * or a display problem, with an optional note, and sends it to the
 * dictionary API's report endpoint. Reports are only sent when the user
 * submits this form.
 */
export function DictionaryMissReport({
  query,
  dictionarySlug,
  returned,
  missing = false,
}: DictionaryMissReportProps) {
  const { message } = AntApp.useApp();
  const initialKind: ReportChoice = missing ? 'not_found' : 'wrong_result';
  const [open, setOpen] = useState(false);
  const [kind, setKind] = useState<ReportChoice>(initialKind);
  const [expected, setExpected] = useState('');
  const [note, setNote] = useState('');
  const [sending, setSending] = useState(false);

  const reset = () => {
    setKind(initialKind);
    setExpected('');
    setNote('');
  };

  const submit = async () => {
    setSending(true);
    try {
      const status = await reportDictionaryMiss({
        query,
        dictionary: dictionarySlug,
        kind,
        expected: kind !== 'bad_render' ? expected : undefined,
        note,
        returned,
      });
      if (status === 'skipped') {
        message.warning('Dictionary API is not configured; report not sent.');
      } else {
        message.success('Thanks, the problem was reported.');
        setOpen(false);
        reset();
      }
    } catch (e) {
      console.warn('[wordbrain] dictionary miss report failed', e);
      message.error('Could not send the report.');
    } finally {
      setSending(false);
    }
  };

  const content = (
    <Space orientation="vertical" size={8} style={{ width: 280 }}>
      {!missing && (
        <Radio.Group
          value={kind}
          onChange={(e) => setKind(e.target.value as ReportChoice)}
          aria-label="Problem type"
        >
          <Space orientation="vertical" size={4}>
            <Radio value="wrong_result">Wrong result</Radio>
            <Radio value="bad_render">Display problem</Radio>
          </Space>
        </Radio.Group>
      )}
      {kind !== 'bad_render' && (
        <Input
          size="small"
          value={expected}
          maxLength={200}
          onChange={(e) => setExpected(e.target.value)}
          placeholder="Word you meant (optional)"
          aria-label="Word you meant"
        />
      )}
      <Input.TextArea
        size="small"
        value={note}
        maxLength={1000}
        autoSize={{ minRows: 2, maxRows: 4 }}
        onChange={(e) => setNote(e.target.value)}
        placeholder="Note (optional)"
        aria-label="Report note"
      />
      <Space style={{ justifyContent: 'flex-end', width: '100%' }}>
        <Button size="small" onClick={() => setOpen(false)}>
          Cancel
        </Button>
        <Button size="small" type="primary" loading={sending} onClick={() => void submit()}>
          Send report
        </Button>
      </Space>
    </Space>
  );

  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      trigger="click"
      placement={missing ? 'top' : 'bottomRight'}
      title={
        <Text>
          {missing ? 'Report missing word' : 'Report a problem with'}{' '}
          <Text strong>&ldquo;{query}&rdquo;</Text>
        </Text>
      }
      content={content}
    >
      {missing ? (
        <Button icon={<FlagOutlined />}>Report missing word</Button>
      ) : (
        <Button type="link" size="small" icon={<FlagOutlined />} style={{ paddingInline: 4 }}>
          Report a problem
        </Button>
      )}
    </Popover>
  );
}

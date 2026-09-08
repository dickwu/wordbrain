'use client';

import { App, Card, Segmented, Space, Switch, Typography } from 'antd';
import { BookOutlined } from '@ant-design/icons';
import { useSettingsStore, type DailyLearningBudgetMinutes } from '@/app/stores/settingsStore';

const { Paragraph, Text } = Typography;

export function LearningPolicySettingsPanel() {
  const { message } = App.useApp();
  const budget = useSettingsStore((s) => s.dailyLearningBudgetMinutes);
  const formRecallEnabled = useSettingsStore((s) => s.formRecallEnabled);
  const setBudget = useSettingsStore((s) => s.setDailyLearningBudgetMinutes);
  const setFormRecall = useSettingsStore((s) => s.setFormRecallEnabled);

  return (
    <Card
      size="small"
      title={
        <span>
          <BookOutlined /> Learning policy
        </span>
      }
    >
      <Paragraph type="secondary" style={{ fontSize: 12 }}>
        Daily sessions read these persisted policy values before creating a plan.
      </Paragraph>
      <Space direction="vertical" size={14} style={{ width: '100%' }}>
        <Space align="center" wrap>
          <Text strong>Daily budget</Text>
          <Segmented
            size="small"
            value={budget}
            options={[
              { label: '5 min', value: 5 },
              { label: '10 min', value: 10 },
              { label: '15 min', value: 15 },
            ]}
            onChange={(value) => {
              void setBudget(value as DailyLearningBudgetMinutes).catch((err) =>
                message.error(`Save daily budget failed: ${err}`)
              );
            }}
          />
        </Space>
        <Space align="center" wrap>
          <Text strong>Word form recall</Text>
          <Switch
            size="small"
            checked={formRecallEnabled}
            onChange={(checked) => {
              void setFormRecall(checked).catch((err) =>
                message.error(`Save form recall policy failed: ${err}`)
              );
            }}
          />
          <Text type="secondary" style={{ fontSize: 12 }}>
            Opt in to reverse recall prompts that ask for the English form from a meaning.
          </Text>
        </Space>
      </Space>
    </Card>
  );
}

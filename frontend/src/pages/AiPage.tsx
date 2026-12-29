import React from 'react';
import { AiChatPanel } from '../components/ai/AiChatPanel';
import { AiConfigPanel } from '../components/ai/AiConfigPanel';
import { AiMemoryPersonasPanel } from '../components/ai/AiMemoryPersonasPanel';
import type { FullStatus } from '../types';

export const AiPage: React.FC<{
  section: 'chat' | 'config';
  status: FullStatus | null;
  onRefresh: () => void;
}> = ({ section, status, onRefresh }) => {
  if (section === 'config') {
    return (
      <div className="space-y-6">
        <AiConfigPanel status={status} onRefresh={onRefresh} />
        <AiMemoryPersonasPanel status={status} onRefresh={onRefresh} />
      </div>
    );
  }

  return <AiChatPanel status={status} onRefresh={onRefresh} />;
};

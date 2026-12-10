import React from 'react';
import i18n from '@/i18n';

type Props = { children: React.ReactNode };
type State = { hasError: boolean };

export class ErrorBoundary extends React.Component<Props, State> {
  state: State = { hasError: false };

  static getDerivedStateFromError(): State {
    return { hasError: true };
  }

  render() {
    if (this.state.hasError) {
      return <p>{i18n.t('common:states.error')}</p>;
    }
    return this.props.children;
  }
}

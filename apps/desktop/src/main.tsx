import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import App from './App';
import { SignIn } from './components/SignIn';
import './styles.css';

const root = document.getElementById('root');
if (root) {
  createRoot(root).render(
    <StrictMode>
      <SignIn>
        <App />
      </SignIn>
    </StrictMode>,
  );
}

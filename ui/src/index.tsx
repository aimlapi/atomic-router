/* @refresh reload */
import { render } from 'solid-js/web';
import { App } from './App';
import { setUnauthorizedListener } from './lib/api';
import { toast } from './lib/toast';
import './styles/main.css';

// Any 401 from the admin REST API clears the stored token (auth.ts) and returns to Login.
setUnauthorizedListener(() => {
  toast.info('Admin token rejected (401) — sign in again.');
});

const root = document.getElementById('root');
if (!root) throw new Error('#root element missing in index.html');
render(() => <App />, root);

import { Route, Router } from '@solidjs/router';
import { Show } from 'solid-js';
import { Layout } from './components/Layout';
import { token } from './lib/auth';
import { ToastViewport } from './lib/toast';
import { Aliases } from './pages/Aliases';
import { Analytics } from './pages/Analytics';
import { Connect } from './pages/Connect';
import { Login } from './pages/Login';
import { Models } from './pages/Models';
import { NotFound } from './pages/NotFound';
import { Overview } from './pages/Overview';
import { PluginDetail } from './pages/PluginDetail';
import { Plugins } from './pages/Plugins';
import { RecordDetail } from './pages/RecordDetail';
import { Records } from './pages/Records';
import { Settings } from './pages/Settings';
import { Tools } from './pages/Tools';

export function App() {
  return (
    <>
      <Show when={token()} fallback={<Login />}>
        <Router root={Layout}>
          <Route path="/" component={Overview} />
          <Route path="/analytics" component={Analytics} />
          <Route path="/connect" component={Connect} />
          <Route path="/plugins" component={Plugins} />
          <Route path="/plugins/:id" component={PluginDetail} />
          <Route path="/models" component={Models} />
          <Route path="/tools" component={Tools} />
          <Route path="/settings" component={Settings} />
          <Route path="/aliases" component={Aliases} />
          <Route path="/records" component={Records} />
          <Route path="/records/:id" component={RecordDetail} />
          <Route path="*" component={NotFound} />
        </Router>
      </Show>
      <ToastViewport />
    </>
  );
}

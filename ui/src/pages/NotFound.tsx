import { A } from '@solidjs/router';
import { Button } from '../components/ui/Button';
import { EmptyState } from '../components/ui/States';

export function NotFound() {
  return (
    <EmptyState
      icon="search"
      title="Page not found"
      description="This client route does not exist. The admin API still lives under /api/v1/admin."
      action={
        <A href="/">
          <Button variant="outline" size="sm">
            Back to overview
          </Button>
        </A>
      }
      class="mt-16"
    />
  );
}

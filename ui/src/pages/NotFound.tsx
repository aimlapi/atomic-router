import { Button, EmptyState } from '../uikit';

export function NotFound() {
  return (
    <EmptyState
      icon="ph:magnifying-glass"
      title="Page not found"
      description="This client route does not exist. The admin API still lives under /api/v1/admin."
      action={
        <Button to="/" variant="outline" size="sm">
          Back to overview
        </Button>
      }
      class="mt-16"
    />
  );
}

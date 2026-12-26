// Transferable aimlapi-front UI kit port (isolated: no app imports).
// Overlay layer scale (D276): tooltip z-[9000] < dialog/modal z-[10000] < popover/menu/select
// z-[10100] < toast z-[11000]; the mobile sidebar overlay stays at z-[1200]/z-[1250].
// Every popover/menu/select/tooltip portals to document.body and positions `fixed` with
// uikit/lib/floating.ts (flip/shift/size/hide) — never `position: absolute` inside a container.
export { AppLogoMark } from './components/AppLogoMark';
export { Badge, type BadgeColor } from './components/Badge';
export { Button, buttonRoundStyle, buttonVariants, type ButtonProps, type ButtonRound, type ButtonSize, type ButtonVariants } from './components/Button';
export { Card, CardContent, CardDescription, CardHeader, CardTitle } from './components/Card';
export { Chart, chartColor, type ChartSeries } from './components/Chart';
export { Checkbox } from './components/Checkbox';
export { Copy } from './components/Copy';
export { DataTable, type Column, type DataTableProps } from './components/DataTable';
export { Dialog, DialogFooter, type DialogProps } from './components/Dialog';
export { Divider } from './components/Divider';
export { DropdownMenu, DropdownMenuButton, DropdownMenuItem } from './components/DropdownMenu';
export { EmptyState } from './components/EmptyState';
export { ErrorState } from './components/ErrorState';
export { FloatingTooltip } from './components/FloatingTooltip';
export { Input, inputVariants, type InputProps, type InputVariants } from './components/Input';
export { KitInput, type KitInputProps } from './components/kit/Input';
export { Label } from './components/Label';
export { MetricCard } from './components/MetricCard';
export { Modal } from './components/Modal';
export { Pagination } from './components/Pagination';
export { SegmentedSwitch, type SegmentedSwitchItem } from './components/SegmentedSwitch';
export { Select, type SelectOption, type SelectProps } from './components/Select';
export { SidebarLink } from './components/SidebarLink';
export { Skeleton, SkeletonLine } from './components/Skeleton';
export { Spinner } from './components/Spinner';
export { TBody, TD, TH, THead, TR, Table } from './components/Table';
export { Tabs, tabDomId, type Tab, type TabsProps } from './components/Tabs';
export { ThemeToggle } from './components/ThemeToggle';
export { ToastViewport, pushToast, toast } from './components/Toast';
export { Toggle } from './components/Toggle';
export { Icon, type IconProps } from './lib/icons';
export { cn } from './lib/cn';
export { formatCompact, formatDate, formatDuration, formatMoney, formatMoneyFixed, formatShortNumber, formatTokens, relativeTime } from './lib/format';
export { THEME_STORAGE_KEY, setThemeMode, theme, toggleTheme } from './lib/theme';

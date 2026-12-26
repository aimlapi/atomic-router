// Icon layer ported from aimlapi-front (Phosphor ph:* primary, lucide:* where the kit uses it).
// Built with unplugin-icons (see vite.config.ts); no runtime icon dependency.
import { Dynamic } from 'solid-js/web';
import type { Component, JSX } from 'solid-js';
import { cn } from './cn';

import PhActivity from '~icons/ph/activity';
import PhArrowClockwise from '~icons/ph/arrow-clockwise';
import PhArrowDown from '~icons/ph/arrow-down';
import PhArrowFatDown from '~icons/ph/arrow-fat-down';
import PhArrowFatUp from '~icons/ph/arrow-fat-up';
import PhArrowLeft from '~icons/ph/arrow-left';
import PhArrowRight from '~icons/ph/arrow-right';
import PhArrowSquareOut from '~icons/ph/arrow-square-out';
import PhArrowUp from '~icons/ph/arrow-up';
import PhArrowsClockwise from '~icons/ph/arrows-clockwise';
import PhBookOpen from '~icons/ph/book-open';
import PhCalendarBlank from '~icons/ph/calendar-blank';
import PhCaretDown from '~icons/ph/caret-down';
import PhCaretLeft from '~icons/ph/caret-left';
import PhCaretRight from '~icons/ph/caret-right';
import PhCaretUp from '~icons/ph/caret-up';
import PhChartBar from '~icons/ph/chart-bar';
import PhChartBarDuotone from '~icons/ph/chart-bar-duotone';
import PhCheck from '~icons/ph/check';
import PhCheckBold from '~icons/ph/check-bold';
import PhCheckCircle from '~icons/ph/check-circle';
import PhCircle from '~icons/ph/circle';
import PhClock from '~icons/ph/clock';
import PhClockCounterClockwise from '~icons/ph/clock-counter-clockwise';
import PhClockCounterClockwiseDuotone from '~icons/ph/clock-counter-clockwise-duotone';
import PhCloudArrowDown from '~icons/ph/cloud-arrow-down';
import PhCopy from '~icons/ph/copy';
import PhCpu from '~icons/ph/cpu';
import PhCpuDuotone from '~icons/ph/cpu-duotone';
import PhCubeDuotone from '~icons/ph/cube-duotone';
import PhCurrencyDollar from '~icons/ph/currency-dollar';
import PhDatabase from '~icons/ph/database';
import PhDotsThree from '~icons/ph/dots-three';
import PhDotsThreeBold from '~icons/ph/dots-three-bold';
import PhDotsThreeVerticalBold from '~icons/ph/dots-three-vertical-bold';
import PhDownloadSimple from '~icons/ph/download-simple';
import PhEye from '~icons/ph/eye';
import PhEyeSlash from '~icons/ph/eye-slash';
import PhFileText from '~icons/ph/file-text';
import PhFunnel from '~icons/ph/funnel';
import PhGearDuotone from '~icons/ph/gear-duotone';
import PhInfo from '~icons/ph/info';
import PhInfoBold from '~icons/ph/info-bold';
import PhKey from '~icons/ph/key';
import PhKeyDuotone from '~icons/ph/key-duotone';
import PhLightning from '~icons/ph/lightning';
import PhLink from '~icons/ph/link';
import PhLinkDuotone from '~icons/ph/link-duotone';
import PhList from '~icons/ph/list';
import PhMagnifyingGlass from '~icons/ph/magnifying-glass';
import PhPackage from '~icons/ph/package';
import PhPencilSimple from '~icons/ph/pencil-simple';
import PhPlug from '~icons/ph/plug';
import PhPlugDuotone from '~icons/ph/plug-duotone';
import PhPlugsDuotone from '~icons/ph/plugs-duotone';
import PhPlus from '~icons/ph/plus';
import PhQuestion from '~icons/ph/question';
import PhShieldCheck from '~icons/ph/shield-check';
import PhSignOut from '~icons/ph/sign-out';
import PhSlidersHorizontal from '~icons/ph/sliders-horizontal';
import PhSparkle from '~icons/ph/sparkle';
import PhSpinnerGap from '~icons/ph/spinner-gap';
import PhSquaresFourDuotone from '~icons/ph/squares-four-duotone';
import PhTrash from '~icons/ph/trash';
import PhTrashSimpleBold from '~icons/ph/trash-simple-bold';
import PhWarning from '~icons/ph/warning';
import PhWarningBold from '~icons/ph/warning-bold';
import PhWarningCircle from '~icons/ph/warning-circle';
import PhWrench from '~icons/ph/wrench';
import PhWrenchDuotone from '~icons/ph/wrench-duotone';
import PhX from '~icons/ph/x';
import PhXBold from '~icons/ph/x-bold';
import PhXCircle from '~icons/ph/x-circle';
import LuChevronDown from '~icons/lucide/chevron-down';
import LuSun from '~icons/lucide/sun';
import LuMoon from '~icons/lucide/moon';
import LuChevronsUpDown from '~icons/lucide/chevrons-up-down';

type IconComponent = Component<JSX.SvgSVGAttributes<SVGSVGElement>>;

const ICONS: Record<string, IconComponent> = {
  'ph:activity': PhActivity,
  'ph:arrow-clockwise': PhArrowClockwise,
  'ph:arrow-down': PhArrowDown,
  'ph:arrow-fat-down': PhArrowFatDown,
  'ph:arrow-fat-up': PhArrowFatUp,
  'ph:arrow-left': PhArrowLeft,
  'ph:arrow-right': PhArrowRight,
  'ph:arrow-square-out': PhArrowSquareOut,
  'ph:arrow-up': PhArrowUp,
  'ph:arrows-clockwise': PhArrowsClockwise,
  'ph:book-open': PhBookOpen,
  'ph:calendar-blank': PhCalendarBlank,
  'ph:caret-down': PhCaretDown,
  'ph:caret-left': PhCaretLeft,
  'ph:caret-right': PhCaretRight,
  'ph:caret-up': PhCaretUp,
  'ph:chart-bar': PhChartBar,
  'ph:chart-bar-duotone': PhChartBarDuotone,
  'ph:check': PhCheck,
  'ph:check-bold': PhCheckBold,
  'ph:check-circle': PhCheckCircle,
  'ph:circle': PhCircle,
  'ph:clock': PhClock,
  'ph:clock-counter-clockwise': PhClockCounterClockwise,
  'ph:clock-counter-clockwise-duotone': PhClockCounterClockwiseDuotone,
  'ph:cloud-arrow-down': PhCloudArrowDown,
  'ph:copy': PhCopy,
  'ph:cpu': PhCpu,
  'ph:cpu-duotone': PhCpuDuotone,
  'ph:cube-duotone': PhCubeDuotone,
  'ph:currency-dollar': PhCurrencyDollar,
  'ph:database': PhDatabase,
  'ph:dots-three': PhDotsThree,
  'ph:dots-three-bold': PhDotsThreeBold,
  'ph:dots-three-vertical-bold': PhDotsThreeVerticalBold,
  'ph:download-simple': PhDownloadSimple,
  'ph:eye': PhEye,
  'ph:eye-slash': PhEyeSlash,
  'ph:file-text': PhFileText,
  'ph:funnel': PhFunnel,
  'ph:gear-duotone': PhGearDuotone,
  'ph:info': PhInfo,
  'ph:info-bold': PhInfoBold,
  'ph:key': PhKey,
  'ph:key-duotone': PhKeyDuotone,
  'ph:lightning': PhLightning,
  'ph:link': PhLink,
  'ph:link-duotone': PhLinkDuotone,
  'ph:list': PhList,
  'ph:magnifying-glass': PhMagnifyingGlass,
  'ph:package': PhPackage,
  'ph:pencil-simple': PhPencilSimple,
  'ph:plug': PhPlug,
  'ph:plug-duotone': PhPlugDuotone,
  'ph:plugs-duotone': PhPlugsDuotone,
  'ph:plus': PhPlus,
  'ph:question': PhQuestion,
  'ph:shield-check': PhShieldCheck,
  'ph:sign-out': PhSignOut,
  'ph:sliders-horizontal': PhSlidersHorizontal,
  'ph:sparkle': PhSparkle,
  'ph:spinner-gap': PhSpinnerGap,
  'ph:squares-four-duotone': PhSquaresFourDuotone,
  'ph:trash': PhTrash,
  'ph:trash-simple-bold': PhTrashSimpleBold,
  'ph:warning': PhWarning,
  'ph:warning-bold': PhWarningBold,
  'ph:warning-circle': PhWarningCircle,
  'ph:wrench': PhWrench,
  'ph:wrench-duotone': PhWrenchDuotone,
  'ph:x': PhX,
  'ph:x-bold': PhXBold,
  'ph:x-circle': PhXCircle,
  'lucide:chevron-down': LuChevronDown,
  'lucide:sun': LuSun,
  'lucide:moon': LuMoon,
  'lucide:chevrons-up-down': LuChevronsUpDown,
};

export interface IconProps {
  name: string;
  class?: string;
  style?: JSX.CSSProperties;
}

export function Icon(props: IconProps) {
  const component = () => ICONS[props.name] ?? ICONS['ph:question']!;
  return (
    <Dynamic
      component={component()}
      class={cn('size-4 shrink-0', props.class)}
      style={props.style}
      aria-hidden="true"
    />
  );
}

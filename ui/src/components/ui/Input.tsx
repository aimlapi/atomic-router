import type { JSX } from 'solid-js';
import { splitProps } from 'solid-js';
import { cn } from '../../lib/cn';
import { type InputVariants, inputVariants } from './input-variants';

export interface InputProps extends Omit<JSX.InputHTMLAttributes<HTMLInputElement>, 'size'> {
  size?: InputVariants['size'];
}

export function Input(props: InputProps) {
  const [local, rest] = splitProps(props, ['size', 'class']);
  return <input class={cn(inputVariants({ size: local.size }), local.class)} {...rest} />;
}

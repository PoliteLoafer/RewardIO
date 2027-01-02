import type { ButtonHTMLAttributes } from 'react'
import { Link, type LinkProps } from 'react-router'

interface Look {
  /** `primary` for the main action of a page, `outline` for the ones next to it. */
  variant?: 'primary' | 'outline'
  /** `small` is for the header. */
  size?: 'normal' | 'small'
}

const BASE =
  'inline-flex cursor-pointer items-center justify-center rounded-xl border border-brand ' +
  'font-semibold no-underline transition-colors disabled:cursor-not-allowed disabled:opacity-60'

const VARIANTS = {
  primary:
    'bg-brand text-on-brand not-disabled:hover:border-brand-strong not-disabled:hover:bg-brand-strong',
  outline: 'bg-surface text-brand not-disabled:hover:bg-brand-tint',
}

const SIZES = {
  normal: 'px-5 py-2',
  small: 'px-3 py-2 text-sm',
}

function look({ variant = 'primary', size = 'normal' }: Look) {
  return `${BASE} ${VARIANTS[variant]} ${SIZES[size]}`
}

type ButtonProps = Look & Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'className'>

/** Something that happens on this page. To go to another one, use `ButtonLink`. */
export function Button({ variant, size, type = 'button', ...button }: ButtonProps) {
  return <button type={type} className={look({ variant, size })} {...button} />
}

/** A link that looks like a button. */
export function ButtonLink({ variant, size, ...link }: Look & Omit<LinkProps, 'className'>) {
  return <Link className={look({ variant, size })} {...link} />
}

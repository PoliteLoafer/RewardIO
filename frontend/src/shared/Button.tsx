import type { ButtonHTMLAttributes } from 'react'
import { Link, type LinkProps } from 'react-router'

interface Look {
  /** `primary` for the main action of a page, `outline` for the ones next to it. */
  variant?: 'primary' | 'outline'
  /** `small` is for the header. */
  size?: 'normal' | 'small'
}

/** The classes are in `styles.css`. */
function look({ variant = 'primary', size = 'normal' }: Look) {
  return `button button-${variant} button-${size}`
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

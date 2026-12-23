import { useEffect, useRef } from 'react';
import { columns, createSpectrum, spectrumTarget } from '@/lib/wordmark-spectrum';
import styles from './TetroBrand.module.css';

function palette(ctx: CanvasRenderingContext2D, colors: string[]) {
  const gradient = ctx.createLinearGradient(0, 0, columns, 0);
  colors.forEach((color, i) => gradient.addColorStop(i / (colors.length - 1), color));
  return gradient;
}

function createPainter(ctx: CanvasRenderingContext2D) {
  ctx.setTransform(ctx.canvas.width / columns, 0, 0, ctx.canvas.height / 100, 0, 0);
  const dark = palette(ctx, ['#48baff', '#59e5ff', '#72ffd5', '#98ff91', '#deff54']);
  const light = palette(ctx, ['#005cde', '#007ecf', '#008e95', '#009e63', '#009347']);
  return (heights: Float32Array) => {
    const night = document.documentElement.classList.contains('dark');
    ctx.clearRect(0, 0, columns, 100);
    ctx.fillStyle = night ? dark : light;
    for (let i = 0; i < columns; i++) {
      const height = heights[i] * 100;
      ctx.fillRect(i, 100 - height, 1, height);
    }
    ctx.fillStyle = night ? '#f2ffff' : '#28d7a0';
    for (let i = 0; i < columns; i++) {
      const height = heights[i] * 100;
      ctx.fillRect(i, 100 - height, 1, Math.min(5, height));
    }
  };
}

/** The CSS wordmark mask clips the entire meter, including its moving tips. */
export function WordmarkSpectrum({ active, level }: { active: boolean; level: number }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const target = useRef(0);
  const wake = useRef<(() => void) | undefined>(undefined);

  useEffect(() => {
    if (!active) return;
    const surface = canvas.current!;
    const ctx = surface.getContext('2d');
    if (!ctx) return;
    const paint = createPainter(ctx);
    const spectrum = createSpectrum();
    let frame = 0, last = 0;
    let visible = false, disposed = false;
    const reset = () => {
      cancelAnimationFrame(frame);
      frame = last = 0;
      spectrum.reset();
      paint(spectrum.heights);
    };
    reset();
    const draw = (now: number) => {
      const moving = spectrum.advance(target.current, last ? now - last : 0);
      paint(spectrum.heights);
      last = moving ? now : 0;
      frame = moving ? requestAnimationFrame(draw) : 0;
    };
    const start = () => {
      if (visible && !frame && target.current) frame = requestAnimationFrame(draw);
    };
    wake.current = start;
    const observer = new IntersectionObserver(entries => {
      if (disposed) return;
      visible = entries[entries.length - 1].isIntersecting;
      if (visible) start();
      else reset();
    });
    observer.observe(surface);
    return () => {
      disposed = true;
      observer.disconnect();
      cancelAnimationFrame(frame);
      wake.current = undefined;
    };
  }, [active]);

  useEffect(() => {
    target.current = active ? spectrumTarget(level) : 0;
    wake.current?.();
  }, [active, level]);

  return <span className={styles.liveInk}>
    <canvas ref={canvas} className={styles.signal} width={columns * 12} height={114} />
  </span>;
}

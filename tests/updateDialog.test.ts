import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import UpdateDialog from '../src/lib/components/UpdateDialog.svelte';
import type { UpdateAvailableInfo, UpdateProgressEvent } from '../src/lib/types';

type DialogProps = {
  open: boolean;
  phase: 'idle' | 'checking' | 'up-to-date' | 'available' | 'downloading' | 'installing' | 'error';
  currentVersion: string;
  availableUpdate: UpdateAvailableInfo | null;
  progress: UpdateProgressEvent | null;
  errorMessage: string | null;
  allowCloseWhileInstalling?: boolean;
  onRecheck: ReturnType<typeof vi.fn>;
  onInstall: ReturnType<typeof vi.fn>;
  onOpenRelease: ReturnType<typeof vi.fn>;
  onClose: ReturnType<typeof vi.fn>;
};

const RELEASES_LATEST_URL = 'https://github.com/LORdDuk/reed/releases/latest';

function makeUpdate(overrides: Partial<UpdateAvailableInfo> = {}): UpdateAvailableInfo {
  return {
    token: 1,
    currentVersion: '1.5.1',
    latestVersion: '1.6.0',
    pubDate: '2026-12-24',
    notes: '新版本说明内容',
    releaseUrl: 'https://github.com/LORdDuk/reed/releases/tag/v1.6.0',
    installKind: 'nsis',
    canAutoInstall: true,
    ...overrides,
  };
}

function makeProps(overrides: Partial<DialogProps> = {}): DialogProps {
  return {
    open: true,
    phase: 'idle',
    currentVersion: '1.5.1',
    availableUpdate: null,
    progress: null,
    errorMessage: null,
    onRecheck: vi.fn(),
    onInstall: vi.fn(),
    onOpenRelease: vi.fn(),
    onClose: vi.fn(),
    ...overrides,
  };
}

describe('UpdateDialog.svelte', () => {
  it('renders nothing while closed and exposes the update dialog layer when open', () => {
    const closed = render(UpdateDialog, { props: makeProps({ open: false }) });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(closed.container.textContent?.trim()).toBe('');
  });

  it('shows the checking and up-to-date phases with their actions', async () => {
    const props = makeProps({ phase: 'checking' });
    const { rerender } = render(UpdateDialog, { props });

    expect(screen.getByRole('dialog', { name: '软件更新 · 留白 Reed' })).toBeTruthy();
    expect(screen.getByText('正在向 GitHub Releases 检查最新版本...')).toBeTruthy();
    expect(screen.getByText(/正在连接更新/)).toBeTruthy();

    await rerender({ ...props, phase: 'up-to-date' });
    expect(screen.getByText('当前已是最新版本 v1.5.1')).toBeTruthy();
    expect(screen.getByText(/未检测到高于/)).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: '查看历史版本' }));
    expect(props.onOpenRelease).toHaveBeenCalledWith(RELEASES_LATEST_URL);
    await fireEvent.click(screen.getByRole('button', { name: '再次检查' }));
    expect(props.onRecheck).toHaveBeenCalledTimes(1);
  });

  it('shows update notes and lets the user install or defer an auto-installable update', async () => {
    const props = makeProps({ phase: 'available', availableUpdate: makeUpdate() });
    render(UpdateDialog, { props });

    expect(screen.getByText(/发现新版本 v1\.5\.1 → v1\.6\.0/)).toBeTruthy();
    expect(screen.getByText(/2026-12-24/)).toBeTruthy();
    expect(screen.getByText('新版本说明内容')).toBeTruthy();
    expect(screen.queryByRole('button', { name: '前往下载便携版' })).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: '前往 Releases' }));
    expect(props.onOpenRelease).toHaveBeenCalledWith(props.availableUpdate!.releaseUrl);
    await fireEvent.click(screen.getByRole('button', { name: '下载并安装' }));
    expect(props.onInstall).toHaveBeenCalledTimes(1);
    await fireEvent.click(screen.getByRole('button', { name: '稍后' }));
    expect(props.onClose).toHaveBeenCalledTimes(1);
  });

  it('explains the portable fallback and routes its button to the release page', async () => {
    const props = makeProps({
      phase: 'available',
      availableUpdate: makeUpdate({ installKind: 'portable', canAutoInstall: false }),
    });
    render(UpdateDialog, { props });

    expect(screen.getByText(/当前为便携版/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: '下载并安装' })).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: '前往下载便携版' }));
    expect(props.onOpenRelease).toHaveBeenCalledWith(props.availableUpdate!.releaseUrl);
  });

  it('reports downloading progress and blocks Escape/close while busy', async () => {
    const props = makeProps({
      phase: 'downloading',
      availableUpdate: makeUpdate(),
      progress: { token: 1, phase: 'downloading', downloadedBytes: 512, totalBytes: 2048 },
    });
    render(UpdateDialog, { props });

    expect(screen.getByText('25%')).toBeTruthy();
    expect(screen.getByText(/正在下载更新包并准备签名校验/)).toBeTruthy();
    const closeButton = screen.getByRole('button', { name: '关闭' }) as HTMLButtonElement;
    expect(closeButton.disabled).toBe(true);

    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(props.onClose).not.toHaveBeenCalled();
  });

  it('keeps Escape blocked while installing unless allowCloseWhileInstalling is set', async () => {
    const props = makeProps({
      phase: 'installing',
      availableUpdate: makeUpdate(),
      progress: { token: 1, phase: 'installing', downloadedBytes: 2048, totalBytes: 2048 },
    });
    const { rerender } = render(UpdateDialog, { props });

    expect(screen.getByText(/校验通过，正在启动安装器并重启/)).toBeTruthy();
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(props.onClose).not.toHaveBeenCalled();

    await rerender({ ...props, allowCloseWhileInstalling: true });
    expect(screen.getByText(/安装器已启动/)).toBeTruthy();
    expect((screen.getByRole('button', { name: '关闭' }) as HTMLButtonElement).disabled).toBe(false);
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(props.onClose).toHaveBeenCalledTimes(1);
  });

  it('shows an error with retry and release actions, falling back to the latest release URL', async () => {
    const props = makeProps({ phase: 'error', errorMessage: '网络连接失败' });
    render(UpdateDialog, { props });

    expect(screen.getByRole('alert').textContent).toContain('网络连接失败');
    await fireEvent.click(screen.getByRole('button', { name: '重试检查' }));
    expect(props.onRecheck).toHaveBeenCalledTimes(1);
    await fireEvent.click(screen.getByRole('button', { name: '前往 Releases' }));
    expect(props.onOpenRelease).toHaveBeenCalledWith(RELEASES_LATEST_URL);
  });

  it('allows Escape to close a non-busy dialog once', async () => {
    const props = makeProps({ phase: 'available', availableUpdate: makeUpdate() });
    render(UpdateDialog, { props });

    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(props.onClose).toHaveBeenCalledTimes(1);
  });

  it('refuses to open release URLs outside HTTPS github.com/LORdDuk/reed/releases/', async () => {
    const props = makeProps({
      phase: 'available',
      availableUpdate: makeUpdate({
        releaseUrl: 'https://evil.example/download',
        canAutoInstall: false,
      }),
    });
    const { rerender } = render(UpdateDialog, { props });

    await fireEvent.click(screen.getByRole('button', { name: '前往 Releases' }));
    await fireEvent.click(screen.getByRole('button', { name: '前往下载便携版' }));
    expect(props.onOpenRelease).not.toHaveBeenCalled();

    await rerender({
      ...props,
      availableUpdate: makeUpdate({ releaseUrl: 'javascript:alert(1)' }),
    });
    await fireEvent.click(screen.getByRole('button', { name: '前往 Releases' }));
    expect(props.onOpenRelease).not.toHaveBeenCalled();
  });
});

(() => {
  const desktop = window.matchMedia('(min-width: 1025px)');
  const root = document.documentElement;
  const animating = new Set();

  // The mobile navigation expands below the header.
  function disclosure(toggle, panel, options = {}) {
    if (!toggle || !panel) return null;
    const owned = [panel];
    let timer;
    const isOpen = () => panel.classList.contains('is-open');
    const finish = () => {
      clearTimeout(timer);
      animating.delete(panel);
      if (!animating.size) root.classList.remove('nav-resizing');
    };
    const setOpen = (requested, restoreFocus = false) => {
      const permanent = options.desktopVisible && desktop.matches;
      const open = Boolean(requested && !permanent);
      const wasOpen = isOpen();
      if (permanent) finish();
      else if (wasOpen !== open) {
        animating.add(panel);
        root.classList.add('nav-resizing');
        clearTimeout(timer);
        timer = setTimeout(finish, parseFloat(getComputedStyle(panel).transitionDuration) * 1000 + 50);
      }
      panel.inert = !permanent && !open;
      panel.classList.toggle('is-open', open);
      toggle.setAttribute('aria-expanded', String(open));
      const label = open ? toggle.dataset.labelClose : toggle.dataset.labelOpen;
      toggle.setAttribute('aria-label', label);
      toggle.title = label;
      if (restoreFocus && !permanent) toggle.focus({preventScroll: true});
    };
    toggle.addEventListener('click', event => {
      const open = !isOpen();
      setOpen(open);
      if (open && event.detail === 0) panel.querySelector('a')?.focus({preventScroll: true});
    });
    toggle.addEventListener('keydown', event => {
      if (event.key !== 'ArrowDown' || (options.desktopVisible && desktop.matches)) return;
      event.preventDefault();
      setOpen(true);
      panel.querySelector('a')?.focus({preventScroll: true});
    });
    for (const area of owned) area.addEventListener('click', event => {
      if (event.target.closest('a[href]')) setOpen(false);
    });
    const outside = target => !toggle.contains(target) && !owned.some(area => area.contains(target));
    document.addEventListener('pointerdown', event => {
      if (isOpen() && outside(event.target)) setOpen(false);
    });
    document.addEventListener('focusin', event => {
      if (isOpen() && outside(event.target)) setOpen(false);
    });
    document.addEventListener('keydown', event => {
      if (event.key === 'Escape' && isOpen()) {
        event.preventDefault();
        setOpen(false, true);
      }
    });
    if (options.desktopVisible) desktop.addEventListener('change', () => {
      const focused = owned.some(area => area.contains(document.activeElement));
      setOpen(false, focused);
    });
    panel.addEventListener('transitionend', event => {
      if (event.target === panel && event.propertyName === 'grid-template-rows') finish();
    });
    window.addEventListener('pagehide', () => {setOpen(false);finish();});
    setOpen(false);
    return {close: () => setOpen(false)};
  }

  disclosure(document.querySelector('[data-nav-toggle]'), document.querySelector('[data-site-nav]'), {
    desktopVisible: true,
  });
})();

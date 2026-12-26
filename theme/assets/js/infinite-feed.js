document.querySelectorAll('[data-infinite-feed]').forEach(root => {
  const items = root.querySelector('[data-infinite-items]');
  const pager = root.querySelector('[data-infinite-pagination]');
  let next = pager?.querySelector('[data-infinite-next]');
  if (!items || !pager || !next || !('IntersectionObserver' in window)) return;

  const status = pager.querySelector('[data-infinite-status]');
  const seen = new Set([...items.querySelectorAll('[data-post-url]')].map(item => item.dataset.postUrl));
  const pageURL = value => {
    const url = new URL(value, location.href);
    url.search = ''; url.hash = '';
    if (url.origin !== location.origin) throw new Error('Unexpected collection origin');
    return url.href;
  };
  const visited = new Set([pageURL(location.href)]);
  const saved = history.state?.infiniteFeed;
  const restore = saved?.path === location.pathname && saved?.root === root.dataset.infiniteRoot ? saved : null;
  let batches = 1, busy = false, failed = false, restoring = true, observer;

  const remember = () => {
    try {
      history.replaceState({...history.state, infiniteFeed: {
        path: location.pathname, root: root.dataset.infiniteRoot, batches, scrollY,
      }}, '');
    } catch { /* Reading and loading still work without history state. */ }
  };

  const append = source => {
    for (const item of source.querySelectorAll('[data-post-url]')) {
      if (seen.has(item.dataset.postUrl)) item.remove();
      else seen.add(item.dataset.postUrl);
    }
    if (root.dataset.infiniteFeed === 'timeline') {
      for (const group of [...source.children]) {
        const entries = group.querySelector('[data-infinite-year-items]');
        if (!entries?.children.length) continue;
        const previous = items.lastElementChild;
        if (previous?.dataset.infiniteYear === group.dataset.infiniteYear) {
          previous.querySelector('[data-infinite-year-items]').append(...entries.children);
        } else items.append(group);
      }
    } else items.append(...source.children);
  };

  const nearBottom = () => {
    if (restoring || failed || busy || !next || !pager.isConnected) return;
    const rect = pager.getBoundingClientRect();
    if (rect.top <= innerHeight + 180 && rect.bottom >= -180) loadMore();
  };

  const loadMore = async () => {
    if (busy || !next) return false;
    busy = true; failed = false;
    pager.classList.remove('has-error');
    root.setAttribute('aria-busy', 'true');
    status.textContent = pager.dataset.loading;
    try {
      const url = pageURL(next.href);
      if (visited.has(url)) throw new Error('Repeated collection page');
      const response = await fetch(url, {headers: {Accept: 'text/html'}, credentials: 'same-origin'});
      if (!response.ok) throw new Error(`Collection request failed: ${response.status}`);
      const doc = new DOMParser().parseFromString(await response.text(), 'text/html');
      const feed = doc.querySelector('[data-infinite-feed]');
      const incoming = feed?.querySelector('[data-infinite-items]');
      if (!incoming || feed.dataset.infiniteRoot !== root.dataset.infiniteRoot || feed.dataset.infiniteFeed !== root.dataset.infiniteFeed) {
        throw new Error('Unexpected collection page');
      }
      const following = feed.querySelector('[data-infinite-next]')?.getAttribute('href');
      const followingURL = following ? pageURL(new URL(following, url)) : null;
      if (followingURL && (visited.has(followingURL) || followingURL === url)) throw new Error('Repeated next page');
      append(incoming);
      visited.add(url); batches += 1;
      if (followingURL) next.href = followingURL;
      else {
        next.remove(); next = null;
        observer?.disconnect();
        if (!pager.querySelector('a')) pager.remove();
      }
      status.textContent = '';
      remember();
      return true;
    } catch {
      failed = true;
      pager.classList.add('has-error');
      status.textContent = pager.dataset.error;
      return false;
    } finally {
      busy = false;
      root.removeAttribute('aria-busy');
      requestAnimationFrame(nearBottom);
    }
  };

  next.addEventListener('click', event => {
    if (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    loadMore();
  });
  window.addEventListener('pagehide', remember);
  pager.classList.add('is-enhanced');

  (async () => {
    for (let count = 1; count < (restore?.batches || 1) && next; count++) {
      if (!await loadMore()) break;
    }
    restoring = false;
    if (restore) scrollTo({top: restore.scrollY || 0, behavior: 'instant'});
    remember();
    if (next) {
      observer = new IntersectionObserver(entries => {
        if (entries.some(entry => entry.isIntersecting)) nearBottom();
      }, {rootMargin: '0px 0px 180px 0px'});
      observer.observe(pager);
    }
  })();
});

const searchForm = document.querySelector('#title-search');
const query = document.querySelector('#query');
const results = document.querySelector('#search-results');
const status = document.querySelector('#search-status');
const ratings = document.querySelector('#rating-buttons');

let timer;
let searchRequest;
let mutationPending = false;
let searchQueued = false;

async function checkResponse(response) {
    if (!response.ok) {
        throw new Error(await response.text());
    }
    return response;
}

async function search(page = 1) {
    const term = query.value.trim();
    if (!term) return;
    if (mutationPending) {
        searchQueued = true;
        return;
    }

    const request = new AbortController();
    searchRequest = request;
    results.setAttribute('aria-busy', 'true');
    status.textContent = 'Searching…';
    try {
        const parameters = new URLSearchParams({ q: term, page });
        const response = await checkResponse(await fetch(`/search?${parameters}`, {
            cache: 'no-store',
            signal: request.signal,
        }));
        const html = await response.text();
        if (searchRequest !== request) return;
        results.querySelector('[data-next-page]')?.remove();
        results.insertAdjacentHTML('beforeend', html);
        const count = results.querySelectorAll('[data-id]').length;
        status.textContent = `${count} ${count === 1 ? 'result' : 'results'} shown.`;
    } catch (error) {
        if (searchRequest === request) status.textContent = error.message || 'Search failed.';
    } finally {
        if (searchRequest === request) {
            searchRequest = undefined;
            results.removeAttribute('aria-busy');
        }
    }
}

function queueSearch(delay) {
    clearTimeout(timer);
    searchRequest?.abort();
    searchRequest = undefined;
    searchQueued = false;
    results.replaceChildren();
    results.removeAttribute('aria-busy');
    status.textContent = '';
    if (query.value.trim()) timer = setTimeout(search, delay);
}

query.addEventListener('input', () => queueSearch(400));
searchForm.addEventListener('submit', event => {
    event.preventDefault();
    queueSearch(0);
});

results.addEventListener('click', async event => {
    const button = event.target.closest('button');
    if (!button || searchRequest || mutationPending) return;
    if (button.dataset.nextPage) {
        await search(Number(button.dataset.nextPage));
        return;
    }

    const row = button.closest('[data-id]');
    if (!row) return;
    const adding = button.hasAttribute('data-add');
    const imdbId = row.dataset.id;
    mutationPending = true;
    button.disabled = true;
    status.textContent = adding ? 'Adding title…' : 'Removing title…';
    try {
        const response = await checkResponse(await fetch(`/saved/${encodeURIComponent(imdbId)}`, {
            method: adding ? 'POST' : 'DELETE',
        }));
        const update = await response.json();
        ratings.innerHTML = update.rating_buttons;
        for (const match of results.querySelectorAll(`[data-id="${CSS.escape(imdbId)}"]`)) {
            match.querySelector('[data-add]').hidden = Boolean(update.rating);
            match.querySelector('[data-saved]').hidden = !update.rating;
            if (update.rating) {
                match.querySelector('[data-rating]').textContent = `In ${update.rating.name}`;
                match.querySelector('[data-view]').href = update.rating.href;
            }
        }
        if (row.isConnected) {
            status.textContent = update.rating ? `Title is in ${update.rating.name}.` : 'Title removed.';
            if (document.activeElement === document.body) {
                row.querySelector(update.rating ? '[data-view]' : '[data-add]').focus();
            }
        }
    } catch (error) {
        status.textContent = error.message || 'Could not update the title.';
    } finally {
        button.disabled = false;
        mutationPending = false;
        if (searchQueued) {
            searchQueued = false;
            await search();
        }
    }
});

const list = document.querySelector('[data-rating-list]');
const series = [...list.querySelectorAll('details[data-series]')];
const storageKey = `expanded-series:${list.dataset.ratingList}`;

try {
    const expanded = new Set(JSON.parse(sessionStorage.getItem(storageKey) ?? '[]'));
    for (const group of series) {
        group.open = expanded.has(group.dataset.series);
    }
} catch {
    // The series can still be opened when session storage is unavailable.
}

function saveExpandedSeries() {
    try {
        const expanded = series.filter(group => group.open).map(group => group.dataset.series);
        sessionStorage.setItem(storageKey, JSON.stringify(expanded));
    } catch {
        // List actions still work when session storage is unavailable.
    }
}

for (const group of series) {
    group.addEventListener('toggle', saveExpandedSeries);
}
list.addEventListener('submit', saveExpandedSeries);

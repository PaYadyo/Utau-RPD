'use strict';

const cache = new Map();

function normalize(str) {
  return String(str || '')
    .toLowerCase()
    .replace(/[\(\)\[\]【】「」『』\-_~～!！?？.,/\\:;'"]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

function isReasonableMatch(queryTitle, queryArtist, trackName, artistName) {
  const qt = normalize(queryTitle);
  const qa = normalize(queryArtist);
  const tt = normalize(trackName);
  const ta = normalize(artistName);

  if (!qt || !tt) return false;

  const titleMatch = tt === qt || (qt.length >= 3 && (tt.includes(qt) || qt.includes(tt)));
  if (!titleMatch) return false;

  if (qt.length < 3) {
    if (!qa || !ta) return false;
    const artistTokens = qa.split(' ').filter((w) => w.length >= 2);
    return artistTokens.some((tok) => ta.includes(tok));
  }

  if (!qa || !ta) return true;
  const artistTokens = qa.split(' ').filter((w) => w.length >= 2);
  if (artistTokens.length === 0) return true;
  return artistTokens.some((tok) => ta.includes(tok)) || ta.includes(qa) || qa.includes(ta);
}

async function fetchJsonWithTimeout(url, timeoutMs = 4000) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    const res = await fetch(url, {
      signal: controller.signal,
      headers: { 'User-Agent': 'utau-discord-rpc/1.0' }
    });
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

async function searchItunes(title, artist) {
  const term = artist ? `${title} ${artist}` : title;
  const data = await fetchJsonWithTimeout(
    `https://itunes.apple.com/search?term=${encodeURIComponent(term)}&media=music&entity=song&limit=5`
  );
  const results = Array.isArray(data && data.results) ? data.results : [];
  for (const item of results) {
    if (item.artworkUrl100 && isReasonableMatch(title, artist, item.trackName, item.artistName)) {
      return {
        coverUrl: item.artworkUrl100.replace(/100x100bb/i, '512x512bb'),
        durationSec: item.trackTimeMillis > 0 ? Math.round(item.trackTimeMillis / 1000) : 0
      };
    }
  }
  return null;
}

async function searchDeezer(title, artist) {
  const term = artist ? `${title} ${artist}` : title;
  const data = await fetchJsonWithTimeout(
    `https://api.deezer.com/search?q=${encodeURIComponent(term)}&limit=5`
  );
  const results = Array.isArray(data && data.data) ? data.data : [];
  for (const item of results) {
    const cover = item.album && (item.album.cover_big || item.album.cover_xl || item.album.cover_medium);
    const artistName = item.artist && item.artist.name;
    if (cover && isReasonableMatch(title, artist, item.title, artistName)) {
      return {
        coverUrl: cover,
        durationSec: item.duration > 0 ? Math.round(item.duration) : 0
      };
    }
  }
  return null;
}

async function searchVocaDb(title, artist) {
  const data = await fetchJsonWithTimeout(
    `https://vocadb.net/api/songs?query=${encodeURIComponent(title)}&fields=MainPicture&maxResults=8`
  );
  const items = Array.isArray(data && data.items) ? data.items : [];

  for (const item of items) {
    const pic = item.mainPicture && (item.mainPicture.urlOriginal || item.mainPicture.urlThumb);
    if (pic && /^https:\/\//i.test(pic) && isReasonableMatch(title, artist, item.name, item.artistString)) {
      return {
        coverUrl: pic,
        durationSec: item.lengthSeconds > 0 ? Math.round(item.lengthSeconds) : 0
      };
    }
  }

  const qt = normalize(title);
  if (qt.length >= 4) {
    for (const item of items) {
      const pic = item.mainPicture && (item.mainPicture.urlOriginal || item.mainPicture.urlThumb);
      if (pic && /^https:\/\//i.test(pic) && normalize(item.name) === qt) {
        return {
          coverUrl: pic,
          durationSec: item.lengthSeconds > 0 ? Math.round(item.lengthSeconds) : 0
        };
      }
    }
  }

  return null;
}

async function lookupTrackInfo(title, artist) {
  const cleanTitle = String(title || '').trim();
  const cleanArtist = String(artist || '').trim();
  if (!cleanTitle) return { coverUrl: null, durationSec: 0 };

  const key = `${cleanTitle.toLowerCase()}|||${cleanArtist.toLowerCase()}`;
  if (cache.has(key)) {
    return cache.get(key);
  }

  let found = await searchItunes(cleanTitle, cleanArtist);
  if (!found) {
    found = await searchDeezer(cleanTitle, cleanArtist);
  }
  if (!found) {
    found = await searchVocaDb(cleanTitle, cleanArtist);
  }
  if (!found && cleanArtist && normalize(cleanTitle).length >= 5) {
    found = await searchItunes(cleanTitle, '') || await searchDeezer(cleanTitle, '');
  }

  const result = found || { coverUrl: null, durationSec: 0 };
  cache.set(key, result);
  return result;
}

async function lookupCoverArt(title, artist) {
  const info = await lookupTrackInfo(title, artist);
  return info.coverUrl;
}

module.exports = { lookupCoverArt, lookupTrackInfo, normalize };

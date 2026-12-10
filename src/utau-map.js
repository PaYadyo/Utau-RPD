'use strict';

const mapCache = new Map();

function decodeHtmlEntities(str) {
  return String(str || '')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&#x27;/gi, "'")
    .replace(/&#(\d+);/g, (_, code) => String.fromCharCode(Number(code)));
}

function getMetaContent(html, attrName, attrValue) {
  const escaped = attrValue.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const re1 = new RegExp(`<meta[^>]+${attrName}=["']${escaped}["'][^>]+content=["']([^"']+)["']`, 'i');
  const m1 = html.match(re1);
  if (m1) return decodeHtmlEntities(m1[1]);
  const re2 = new RegExp(`<meta[^>]+content=["']([^"']+)["'][^>]+${attrName}=["']${escaped}["']`, 'i');
  const m2 = html.match(re2);
  return m2 ? decodeHtmlEntities(m2[1]) : '';
}

async function fetchMapInfo(mapId) {
  const id = String(mapId || '').trim();
  if (!id) return null;
  if (mapCache.has(id)) return mapCache.get(id);

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 5000);

  try {
    const res = await fetch(`https://utau.link/karaoke/maps/${encodeURIComponent(id)}`, {
      signal: controller.signal,
      headers: { 'User-Agent': 'utau-discord-rpc/1.0' }
    });
    if (!res.ok) return null;

    const html = await res.text();
    const ogTitle = getMetaContent(html, 'property', 'og:title');
    const ogDesc = getMetaContent(html, 'property', 'og:description');
    const ogImage = getMetaContent(html, 'property', 'og:image');
    const ogUrl = getMetaContent(html, 'property', 'og:url') || `https://utau.link/maps/${id}`;
    const titleTagMatch = html.match(/<title>([^<]+)<\/title>/i);
    const fullTitleTag = titleTagMatch ? decodeHtmlEntities(titleTagMatch[1]) : '';

    // Parse artist from "<title>Song (JP) - Artist | K-STAGE Karaoke</title>"
    let artist = '';
    const beforePipe = fullTitleTag.split('|')[0] || '';
    const dashIdx = beforePipe.lastIndexOf(' - ');
    if (dashIdx !== -1) {
      artist = beforePipe.slice(dashIdx + 3).trim();
    }

    // Fallback: parse artist from og:description "Sing ... by <Artist> karaoke online..."
    if (!artist && ogDesc) {
      const byMatch = ogDesc.match(/\sby\s+(.+?)\s+karaoke online/i);
      if (byMatch) {
        artist = byMatch[1].replace(/\s*\([^)]*\)\s*$/, '').trim();
      }
    }

    // Parse difficulty e.g. "Easy (1.65★)"
    let difficulty = '';
    if (ogDesc) {
      const diffMatch = ogDesc.match(/on K-STAGE\.\s*([^・]+)/i);
      if (diffMatch) {
        difficulty = diffMatch[1].trim();
      }
    }

    const info = {
      mapId: id,
      title: ogTitle || beforePipe.slice(0, dashIdx > 0 ? dashIdx : undefined).trim() || `Map #${id}`,
      artist: artist || 'Utau (utau.link)',
      difficulty,
      ogImage: ogImage && /^https:\/\//i.test(ogImage) ? ogImage : null,
      mapUrl: ogUrl
    };

    mapCache.set(id, info);
    return info;
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

module.exports = { fetchMapInfo };

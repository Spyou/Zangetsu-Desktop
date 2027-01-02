// Put around every provider's own code. The app fills in the two marks below:
// the id, as a quoted string, and the code.
(function(){
  var __SOURCE_ID = __ID__;
  var fetch = function(url, opts) { return globalThis.__fetch(__SOURCE_ID, url, opts); };
  var extractVideo = function(url, opts) { return globalThis.extractVideo(url, opts); };
  var console = {
    log:   function() { globalThis.__console(__SOURCE_ID, 'log', arguments); },
    warn:  function() { globalThis.__console(__SOURCE_ID, 'warn', arguments); },
    error: function() { globalThis.__console(__SOURCE_ID, 'error', arguments); },
    info:  function() { globalThis.__console(__SOURCE_ID, 'info', arguments); },
    debug: function() { globalThis.__console(__SOURCE_ID, 'debug', arguments); }
  };
  __CODE__
  globalThis.__providers[__ID__] = {
    getInfo:         typeof getInfo === 'function' ? getInfo : null,
    getHome:         typeof getHome === 'function' ? getHome : null,
    getHomePage:     typeof getHomePage === 'function' ? getHomePage : null,
    popular:         typeof popular === 'function' ? popular : null,
    search:          typeof search === 'function' ? search : null,
    getDetail:       typeof getDetail === 'function' ? getDetail : null,
    getEpisodes:     typeof getEpisodes === 'function' ? getEpisodes : null,
    getVideoSources: typeof getVideoSources === 'function' ? getVideoSources : null,
    getSettings:     typeof getSettings === 'function' ? getSettings : null,
    // Manga/novel leaf + Sozo Read compat names (Task E4). No anime/movie
    // provider's JS defines any of these, so they're always null there —
    // purely additive, zero behavior change for existing video sources.
    getPages:          typeof getPages === 'function' ? getPages : null,
    getText:           typeof getText === 'function' ? getText : null,
    getChapters:       typeof getChapters === 'function' ? getChapters : null,
    getChapterContent: typeof getChapterContent === 'function' ? getChapterContent : null
  };
})();

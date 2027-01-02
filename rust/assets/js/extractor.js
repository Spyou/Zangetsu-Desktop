// Put around every extractor's own code. The app fills in the two marks below:
// the id, as a quoted string, and the code.
(function(){
  var __EX_ID = __ID__;
  var fetch = function(url, opts) { return globalThis.__fetch('ex:' + __EX_ID, url, opts); };
  var extractVideo = function(url, opts) { return globalThis.extractVideo(url, opts); };
  var console = {
    log:   function() { globalThis.__console('ex:' + __EX_ID, 'log', arguments); },
    warn:  function() { globalThis.__console('ex:' + __EX_ID, 'warn', arguments); },
    error: function() { globalThis.__console('ex:' + __EX_ID, 'error', arguments); }
  };
  __CODE__
  var __info = (typeof getInfo === 'function') ? getInfo() : { hosts: [] };
  var __hosts = (__info && __info.hosts) ? __info.hosts : [];
  for (var i = 0; i < __hosts.length; i++) {
    var __h = String(__hosts[i]).toLowerCase().replace(/^www\./, '');
    globalThis.__extractors[__h] = { info: __info, extract: (typeof extract === 'function' ? extract : null) };
  }
})();

// Pikna text recognition through the Vision framework that ships with macOS.
// It is started as `osascript -l JavaScript -e <this script>`; keep it ASCII only.
//
// Input, as environment variables:
//   PIKNA_OCR_IMAGES  paths of the images to read, one per line (PNG files)
//   PIKNA_OCR_SIZES   "width height" in pixels of each image, one per line
//                     (Vision answers in fractions of the image, so the size is needed)
//   PIKNA_OCR_LANGS   wanted languages (BCP-47, comma separated, tried in this order);
//                     empty = the languages the user prefers in System Settings
//   PIKNA_OCR_LIST    1 = only list the languages Vision can recognise
//
// Output on stdout, one record per line with tab separated fields (see src/ocr/protocol.rs):
//   langs <tag> <name>                   (list mode) a language Vision can recognise
//   lang <tag> <name>                    the languages that were used
//   line <image> <x> <y> <w> <h> <text>  a line of text and its box in pixels, origin top left
//   word <x> <y> <w> <h> <text>          a word of the line just above and its own box (best effort,
//                                        left out when Vision cannot give the box of a range)
//   error nolang <installed tags>        none of the wanted languages is available
//   error other <reason>
//
// The value of the last expression is what osascript prints.

(function () {
  ObjC.import('Foundation');
  ObjC.import('Vision');

  var out = [];
  function emit() {
    var fields = [];
    for (var i = 0; i < arguments.length; i++) {
      fields.push(String(arguments[i]).replace(/[\t\r\n]+/g, ' '));
    }
    out.push(fields.join('\t'));
  }
  function result() {
    return out.join('\n') + '\n';
  }
  function split(text, separator) {
    return String(text || '')
      .split(separator)
      .map(function (s) { return s.trim(); })
      .filter(function (s) { return s.length > 0; });
  }
  // "zh-Hans" matches "zh-Hans-CN" and the other way round, "en" matches "en-US"
  function same(a, b) {
    var x = a.toLowerCase();
    var y = b.toLowerCase();
    return x === y || x.indexOf(y + '-') === 0 || y.indexOf(x + '-') === 0;
  }
  function firstMatch(tag, supported) {
    for (var i = 0; i < supported.length; i++) {
      if (same(tag, supported[i])) {
        return supported[i];
      }
    }
    return null;
  }

  try {
    var env = ObjC.deepUnwrap($.NSProcessInfo.processInfo.environment);
    var paths = split(env.PIKNA_OCR_IMAGES, '\n');
    var sizes = split(env.PIKNA_OCR_SIZES, '\n').map(function (s) {
      var parts = s.split(/\s+/);
      return { w: Number(parts[0]), h: Number(parts[1]) };
    });
    var wanted = split(env.PIKNA_OCR_LANGS, ',');

    var supported = [];
    try {
      var probe = $.VNRecognizeTextRequest.alloc.init;
      supported = ObjC.deepUnwrap(probe.supportedRecognitionLanguagesAndReturnError(Ref())) || [];
    } catch (e) {
      supported = [];
    }

    if (env.PIKNA_OCR_LIST === '1') {
      supported.forEach(function (tag) { emit('langs', tag, tag); });
      return result();
    }

    var use = [];
    var candidates = wanted.length > 0 ? wanted : (ObjC.deepUnwrap($.NSLocale.preferredLanguages) || []);
    candidates.forEach(function (tag) {
      var found = firstMatch(tag, supported);
      if (found !== null && use.indexOf(found) < 0) {
        use.push(found);
      }
    });
    if (wanted.length > 0 && use.length === 0) {
      emit('error', 'nolang', supported.join(','));
      return result();
    }
    var label = use.length > 0 ? use.join(', ') : 'auto';
    emit('lang', label, label);

    for (var index = 0; index < paths.length; index++) {
      var request = $.VNRecognizeTextRequest.alloc.init;
      if (use.length > 0) {
        request.recognitionLanguages = $(use);
      } else {
        try { request.automaticallyDetectsLanguage = true; } catch (e) {}
      }
      var url = $.NSURL.fileURLWithPath(paths[index]);
      var handler = $.VNImageRequestHandler.alloc.initWithURLOptions(url, $({}));
      var failure = Ref();
      if (!handler.performRequestsError($([request]), failure)) {
        var reason = failure[0] ? ObjC.unwrap(failure[0].localizedDescription) : 'Vision gave no reason';
        emit('error', 'other', reason);
        return result();
      }
      var found = request.results;
      var count = found ? Number(found.count) : 0;
      var size = sizes[index] || { w: 0, h: 0 };
      for (var k = 0; k < count; k++) {
        var observation = found.objectAtIndex(k);
        var top = observation.topCandidates(1);
        if (Number(top.count) === 0) {
          continue;
        }
        var box = observation.boundingBox;
        var candidate = top.objectAtIndex(0);
        var text = ObjC.unwrap(candidate.string);
        // Vision's boxes are fractions of the image with the origin at the bottom left
        emit(
          'line',
          index,
          (box.origin.x * size.w).toFixed(1),
          ((1 - box.origin.y - box.size.height) * size.h).toFixed(1),
          (box.size.width * size.w).toFixed(1),
          (box.size.height * size.h).toFixed(1),
          text
        );
        // The box of every run of non-blank characters, so that single characters can be picked on the
        // picture. Best effort: if Vision refuses, the line simply has no word records. The offsets of a
        // JavaScript string are UTF-16 units, the same units NSString ranges use.
        var words = [];
        try {
          var run = /\S+/g;
          var hit;
          while ((hit = run.exec(text)) !== null) {
            var range = { location: hit.index, length: hit[0].length };
            var part = candidate.boundingBoxForRangeError(range, Ref());
            var wb = part.boundingBox;
            words.push([
              (wb.origin.x * size.w).toFixed(1),
              ((1 - wb.origin.y - wb.size.height) * size.h).toFixed(1),
              (wb.size.width * size.w).toFixed(1),
              (wb.size.height * size.h).toFixed(1),
              hit[0]
            ]);
          }
        } catch (e) {
          words = [];
        }
        words.forEach(function (w) { emit('word', w[0], w[1], w[2], w[3], w[4]); });
      }
    }
    return result();
  } catch (e) {
    emit('error', 'other', e.message || String(e));
    return result();
  }
})();

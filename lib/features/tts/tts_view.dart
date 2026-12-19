import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_bloc/flutter_bloc.dart';
import 'package:scrollable_positioned_list/scrollable_positioned_list.dart';

import '../../l10n/l10n.dart';
import 'system_tts.dart';
import 'tts_cubit.dart';
import 'tts_controls.dart';
import 'tts_theme.dart';

/// The listening screen: the chapter's sentences, the one being read
/// highlighted and kept in view, and the controls under them.
class TtsView extends StatefulWidget {
  /// Creates the screen for [cubit].
  const TtsView({
    super.key,
    required this.cubit,
    this.voice,
    required this.style,
    this.textDirection,
    required this.names,
    required this.onNamesChanged,
  });

  /// The read-aloud state.
  final TtsCubit cubit;

  /// The voice output, for the voice picker; null in tests.
  final SystemTts? voice;

  /// The reader's text style.
  final TextStyle style;

  /// The chapter's text direction.
  final TextDirection? textDirection;

  /// The saved name pronunciations.
  final Map<String, String> names;

  /// Saves edited name pronunciations.
  final ValueChanged<Map<String, String>> onNamesChanged;

  @override
  State<TtsView> createState() => _TtsViewState();
}

/// Scrolls the sentence being read into view.
class _TtsViewState extends State<TtsView> {
  final _list = ItemScrollController();
  final _offset = ScrollOffsetController();
  final _viewport = GlobalKey();
  final _activeText = GlobalKey();

  /// The read-aloud state.
  TtsCubit get _cubit => widget.cubit;

  @override
  void initState() {
    super.initState();
    _cubit.word.addListener(_followWord);
    _follow(_cubit.state);
  }

  @override
  void dispose() {
    _cubit.word.removeListener(_followWord);
    super.dispose();
  }

  /// Keeps the word being said in view.
  void _followWord() {
    if (_cubit.word.value != null) _follow(_cubit.state);
  }

  /// Brings the paragraph being read on screen after the next frame.
  void _follow(TtsState state) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_list.isAttached || state.index != _cubit.state.index) {
        return;
      }
      if (_activeText.currentContext == null) {
        _list.jumpTo(index: state.paragraph);
        WidgetsBinding.instance.addPostFrameCallback(
          (_) => _revealSentence(state),
        );
      } else {
        _revealSentence(state);
      }
    });
  }

  /// Scrolls just enough to show the sentence (or word) being read.
  void _revealSentence(TtsState state) {
    if (!mounted || state.index != _cubit.state.index || !_list.isAttached) {
      return;
    }
    final text = _activeText.currentContext?.findRenderObject();
    final viewport = _viewport.currentContext?.findRenderObject();
    if (text is! RenderParagraph || viewport is! RenderBox) return;
    final sentences = _cubit.paragraphs[state.paragraph];
    final start = sentences
        .take(state.sentence)
        .fold(0, (length, sentence) => length + sentence.length + 1);
    final word = _cubit.word.value;
    final boxes = text.getBoxesForSelection(
      TextSelection(
        baseOffset: start + (word?.start ?? 0),
        extentOffset: start + (word?.end ?? sentences[state.sentence].length),
      ),
    );
    if (boxes.isEmpty) return;
    final top =
        text.localToGlobal(Offset(0, boxes.first.top)).dy -
        viewport.localToGlobal(Offset.zero).dy;
    final bottom = top + boxes.last.bottom - boxes.first.top;
    final height = viewport.size.height;
    final double offset;
    if (top < 0 || bottom - top >= height) {
      offset = top - 16;
    } else if (bottom > height - 16) {
      offset = (bottom - height * 0.8).clamp(0.0, top);
    } else {
      return;
    }
    if (offset.abs() < 1) return;
    unawaited(
      _offset.animateScroll(
        offset: offset,
        duration: const Duration(milliseconds: 220),
        curve: Curves.easeOut,
      ),
    );
  }

  /// Opens the name pronunciations editor.
  Future<void> _editNames() async {
    var text = widget.names.entries
        .map((e) => '${e.key}=${e.value}')
        .join('\n');
    final names = await showDialog<Map<String, String>>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(context.l10n.ttsNamePronunciations),
        content: TextFormField(
          initialValue: text,
          minLines: 3,
          maxLines: 8,
          decoration: InputDecoration(
            hintText: context.l10n.ttsNameHint,
            helperText: 'Siobhan=Shivawn',
          ),
          onChanged: (value) => text = value,
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(context.l10n.cancel),
          ),
          TextButton(
            onPressed: () {
              final replacements = <String, String>{};
              for (final line in text.split('\n')) {
                final separator = line.indexOf('=');
                if (separator < 0) continue;
                final name = line.substring(0, separator).trim();
                final value = line.substring(separator + 1).trim();
                if (name.isNotEmpty && value.isNotEmpty) {
                  replacements[name] = value;
                }
              }
              Navigator.pop(context, replacements);
            },
            child: Text(context.l10n.save),
          ),
        ],
      ),
    );
    if (mounted && names != null) widget.onNamesChanged(names);
  }

  @override
  Widget build(BuildContext context) => BlocConsumer<TtsCubit, TtsState>(
    bloc: _cubit,
    listenWhen: (previous, current) => previous.index != current.index,
    listener: (_, state) => _follow(state),
    builder: (context, state) {
      final scheme = ttsScheme();
      return Column(
        children: [
          Expanded(
            child: SafeArea(
              top: false,
              bottom: false,
              child: Center(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 680),
                  child: SizedBox.expand(
                    key: _viewport,
                    child: ScrollablePositionedList.builder(
                      itemScrollController: _list,
                      scrollOffsetController: _offset,
                      initialScrollIndex: state.paragraph,
                      padding: const EdgeInsets.fromLTRB(20, 16, 20, 24),
                      itemCount: _cubit.paragraphs.length,
                      itemBuilder: (_, paragraph) => _SpeechParagraph(
                        textKey: paragraph == state.paragraph
                            ? _activeText
                            : null,
                        sentences: _cubit.paragraphs[paragraph],
                        active: paragraph == state.paragraph
                            ? state.sentence
                            : null,
                        word: paragraph == state.paragraph ? _cubit.word : null,
                        style: widget.style,
                        textDirection: widget.textDirection,
                        highlight: scheme.primaryContainer,
                        highlightText: scheme.onPrimaryContainer,
                        onTap: (sentence) =>
                            _cubit.startAt(paragraph, sentence),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
          TtsControls(
            cubit: _cubit,
            state: state,
            voice: widget.voice,
            onEditNames: _editNames,
          ),
        ],
      );
    },
  );
}

/// One paragraph; click a sentence to read from there.
class _SpeechParagraph extends StatefulWidget {
  /// Creates the paragraph.
  const _SpeechParagraph({
    required this.textKey,
    required this.sentences,
    required this.active,
    required this.word,
    required this.style,
    required this.highlight,
    required this.highlightText,
    required this.textDirection,
    required this.onTap,
  });

  final Key? textKey;
  final List<String> sentences;
  final int? active;
  final ValueListenable<TtsWord?>? word;
  final TextStyle style;
  final Color highlight;
  final Color highlightText;
  final TextDirection? textDirection;
  final ValueChanged<int> onTap;

  @override
  State<_SpeechParagraph> createState() => _SpeechParagraphState();
}

/// Owns the click recognizers of the sentences.
class _SpeechParagraphState extends State<_SpeechParagraph> {
  final _taps = <TapGestureRecognizer>[];

  @override
  void dispose() {
    for (final tap in _taps) {
      tap.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    while (_taps.length < widget.sentences.length) {
      final index = _taps.length;
      _taps.add(TapGestureRecognizer()..onTap = () => widget.onTap(index));
    }
    final word = widget.word;
    return Padding(
      padding: const EdgeInsets.only(bottom: 16),
      child: word == null
          ? _text(null)
          : ValueListenableBuilder(
              valueListenable: word,
              builder: (_, word, _) => _text(word),
            ),
    );
  }

  /// The paragraph text with the active sentence (or word) highlighted.
  Widget _text(TtsWord? word) => Text.rich(
    key: widget.textKey,
    TextSpan(
      children: [
        for (final (index, sentence) in widget.sentences.indexed)
          if (index != widget.active)
            TextSpan(
              text: index == 0 ? sentence : ' $sentence',
              recognizer: _taps[index],
            )
          else
            ..._activeSpans(index, sentence, word),
      ],
    ),
    style: widget.style,
    textDirection: widget.textDirection,
  );

  /// The spans of the sentence being read.
  List<TextSpan> _activeSpans(int index, String sentence, TtsWord? word) {
    final tap = _taps[index];
    final prefix = index == 0 ? '' : ' ';
    final highlight = TextStyle(
      backgroundColor: widget.highlight,
      color: widget.highlightText,
    );
    if (word == null || word.end > sentence.length) {
      return [
        TextSpan(text: '$prefix$sentence', style: highlight, recognizer: tap),
      ];
    }
    return [
      TextSpan(
        text: '$prefix${sentence.substring(0, word.start)}',
        recognizer: tap,
      ),
      TextSpan(
        text: sentence.substring(word.start, word.end),
        style: highlight,
        recognizer: tap,
      ),
      TextSpan(text: sentence.substring(word.end), recognizer: tap),
    ];
  }
}

import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/di/injector.dart';
import '../../core/models/provider_info.dart';
import '../../core/profiles/viewer_profile.dart';
import '../../core/theme/app_colors.dart';
import '../../core/theme/app_text.dart';
import '../auth/auth_cubit.dart';
import '../comments/comment_mangabaka.dart';
import '../comments/comments_subject.dart';
import '../comments/comments_tab.dart';

/// The comments for the chapter being read, in a panel on the right of the reader.
///
/// Same thread as the Comments tab on the title's Detail page: MAL id when
/// there is one, else the exact MangaBaka match (only looked up when signed
/// in, like Detail does).
Future<void> showReaderComments(
  BuildContext context, {
  required String title,
  required int? malId,
  required bool novel,
  required double? chapterNumber,
}) async {
  final signedIn = sl<AuthCubit>().state.isLoggedIn;
  MangabakaMatch? mb;
  if (malId == null && signedIn) {
    mb = await mangabakaForTitle(title, novel: novel);
    if (!context.mounted) return;
  }
  final profile = sl<ViewerProfileStore>().activeProfile;
  final label = chapterNumber == null
      ? null
      : 'Chapter ${chapterNumber == chapterNumber.roundToDouble() ? chapterNumber.round() : chapterNumber}';
  await showGeneralDialog<void>(
    context: context,
    barrierDismissible: true,
    barrierLabel: 'Close comments',
    barrierColor: Colors.black54,
    transitionDuration: const Duration(milliseconds: 180),
    transitionBuilder: (_, animation, _, child) => SlideTransition(
      position: Tween(
        begin: const Offset(1, 0),
        end: Offset.zero,
      ).animate(CurvedAnimation(parent: animation, curve: Curves.easeOutCubic)),
      child: child,
    ),
    pageBuilder: (panel, _, _) {
      final width = math.min(MediaQuery.sizeOf(panel).width, 460.0);
      return Align(
        alignment: Alignment.centerRight,
        child: SizedBox(
          width: width,
          height: double.infinity,
          child: Material(
            color: AppColors.surface,
            child: SafeArea(
              child: Column(
                children: [
                  Padding(
                    padding: const EdgeInsets.fromLTRB(20, 14, 8, 2),
                    child: Row(
                      children: [
                        Expanded(
                          child: Text(
                            label == null ? 'Comments' : 'Comments · $label',
                            style: AppText.headline,
                          ),
                        ),
                        IconButton(
                          tooltip: 'Close',
                          onPressed: () => Navigator.of(panel).pop(),
                          icon: const Icon(Icons.close_rounded),
                        ),
                      ],
                    ),
                  ),
                  Expanded(
                    child: CommentsTab(
                      target: CommentTarget(
                        type: novel ? ProviderType.novel : ProviderType.manga,
                        malId: malId ?? mb?.malId,
                        mangabakaId: malId == null ? mb?.id : null,
                      ),
                      episodes: [(number: chapterNumber, season: null)],
                      showChips: false,
                      profileId: profile.id,
                      isKids: profile.isKids,
                      signedIn: signedIn,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
    },
  );
}

package zangetsu.test;

import eu.kanade.tachiyomi.animesource.model.AnimeFilterList;
import eu.kanade.tachiyomi.animesource.model.AnimesPage;
import eu.kanade.tachiyomi.animesource.model.SAnime;
import eu.kanade.tachiyomi.animesource.model.SEpisode;
import eu.kanade.tachiyomi.animesource.model.Video;
import eu.kanade.tachiyomi.animesource.online.AnimeHttpSource;
import java.util.Collections;
import java.util.List;
import kotlin.coroutines.Continuation;
import okhttp3.Request;
import okhttp3.Response;

/** An Aniyomi extension for our tests. It asks no website for anything. */
public class TestShow extends AnimeHttpSource {
    static final int VERSION = Version.CODE;

    @Override public long getId() { return 4242L; }
    @Override public String getName() { return "Test Show"; }
    @Override public String getLang() { return "en"; }
    @Override public String getBaseUrl() { return "https://show.invalid"; }
    @Override public boolean getSupportsLatest() { return true; }

    private static SAnime show(String title) {
        SAnime show = SAnime.Companion.create();
        show.setUrl("/show/1");
        show.setTitle(title + " " + VERSION);
        show.setGenre("Action, Comedy");
        show.setStatus(1);
        return show;
    }

    private static SEpisode episode(int number) {
        SEpisode episode = SEpisode.Companion.create();
        episode.setUrl("/watch/" + number);
        episode.setName("Episode " + number);
        episode.setEpisode_number(number + 0.1f);
        return episode;
    }

    @Override
    public Object getPopularAnime(int page, Continuation<? super AnimesPage> then) {
        return new AnimesPage(Collections.singletonList(show("Popular")), false);
    }

    @Override
    public Object getLatestUpdates(int page, Continuation<? super AnimesPage> then) {
        throw new IllegalStateException("no latest shows");
    }

    @Override
    public Object getSearchAnime(
        int page, String query, AnimeFilterList filters, Continuation<? super AnimesPage> then) {
        if (query.equals("crash")) Runtime.getRuntime().halt(7);
        return new AnimesPage(Collections.singletonList(show(query)), false);
    }

    @Override
    public Object getAnimeDetails(SAnime anime, Continuation<? super SAnime> then) {
        return show("About");
    }

    @Override
    public Object getEpisodeList(SAnime anime, Continuation<? super List<? extends SEpisode>> then) {
        return java.util.Arrays.asList(episode(2), episode(1));
    }

    private static Video video(String title, String url, boolean ready) {
        return new Video(
            url, title, null, null, null, false, Collections.emptyList(), Collections.emptyList(),
            Collections.emptyList(), Collections.emptyList(), Collections.emptyList(),
            Collections.emptyList(), "", ready);
    }

    @Override
    public Object getVideoList(SEpisode episode, Continuation<? super List<Video>> then) {
        return java.util.Arrays.asList(
            video("1080p", "https://show.invalid/a.m3u8", true), video("Dub - 720p", "", false));
    }

    /** Only now the second one gets its address. */
    @Override
    public Object resolveVideo(Video video, Continuation<? super Video> then) {
        return video(video.getVideoTitle(), "https://show.invalid/b.mp4", true);
    }

    private static IllegalStateException unused() {
        return new IllegalStateException("not used");
    }

    @Override protected Request popularAnimeRequest(int page) { throw unused(); }
    @Override protected AnimesPage popularAnimeParse(Response answer) { throw unused(); }
    @Override protected Request searchAnimeRequest(int page, String query, AnimeFilterList filters) { throw unused(); }
    @Override protected AnimesPage searchAnimeParse(Response answer) { throw unused(); }
    @Override protected Request latestUpdatesRequest(int page) { throw unused(); }
    @Override protected AnimesPage latestUpdatesParse(Response answer) { throw unused(); }
    @Override protected SAnime animeDetailsParse(Response answer) { throw unused(); }
    @Override protected List<SEpisode> episodeListParse(Response answer) { throw unused(); }
}

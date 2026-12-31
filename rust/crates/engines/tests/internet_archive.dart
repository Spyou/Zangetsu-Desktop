// A Mangayomi source for old films on archive.org, which are free to watch.
// Only for tests: it shows that a real website works through the Dart helper.
import 'package:mangayomi/bridge_lib.dart';
import 'dart:convert';

class InternetArchive extends MProvider {
  InternetArchive({required this.source});

  MSource source;

  final Client client = Client(source);

  @override
  Future<MPages> getPopular(int page) => search("", page, FilterList([]));

  @override
  Future<MPages> getLatestUpdates(int page) => search("", page, FilterList([]));

  @override
  Future<MPages> search(String query, int page, FilterList filterList) async {
    final wanted = query == ""
        ? "collection:(silent_films OR Comedy_Films)"
        : "collection:feature_films AND title:($query)";
    final words =
        Uri.encodeQueryComponent(
            "mediatype:movies AND format:(h.264 OR MPEG4) AND $wanted");
    final res = await client.get(Uri.parse(
        "${source.baseUrl}/advancedsearch.php?q=$words&fl[]=identifier&fl[]=title&sort[]=downloads+desc&rows=20&page=$page&output=json"));
    final response = json.decode(res.body)["response"];
    List<MManga> films = [];
    for (final item in response["docs"]) {
      MManga film = MManga();
      film.name = item["title"].toString();
      film.link = item["identifier"].toString();
      film.imageUrl = "${source.baseUrl}/services/img/${item["identifier"]}";
      films.add(film);
    }
    return MPages(films, response["numFound"] > page * 20);
  }

  @override
  Future<MManga> getDetail(String url) async {
    final res = await client.get(Uri.parse("${source.baseUrl}/metadata/$url"));
    final data = json.decode(res.body);
    MManga film = MManga();
    film.name = "${data["metadata"]["title"] ?? url}";
    film.description = "${data["metadata"]["description"] ?? ""}";
    film.status = MStatus.completed;
    film.chapters = [MChapter(name: "Film", url: url)];
    return film;
  }

  @override
  Future<List<MVideo>> getVideoList(String url) async {
    final res = await client.get(Uri.parse("${source.baseUrl}/metadata/$url"));
    final data = json.decode(res.body);
    List<MVideo> videos = [];
    for (final file in data["files"]) {
      final name = file["name"].toString();
      if (name.endsWith(".mp4")) {
        final link =
            "${source.baseUrl}/download/$url/${Uri.encodeComponent(name)}";
        MVideo video = MVideo();
        video
          ..url = link
          ..originalUrl = link
          ..quality = file["format"].toString();
        videos.add(video);
      }
    }
    return videos;
  }
}

InternetArchive main(MSource source) {
  return InternetArchive(source: source);
}

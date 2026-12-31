// A made-up Mangayomi source for tests. It reads pages from the test's own server.
import 'package:mangayomi/bridge_lib.dart';
import 'dart:convert';

class TestSource extends MProvider {
  TestSource({required this.source});

  MSource source;

  final Client client = Client(source);

  @override
  Future<MPages> getPopular(int page) => search("", page, FilterList([]));

  @override
  Future<MPages> getLatestUpdates(int page) async {
    final res = await client.get(Uri.parse("${source.baseUrl}/protected"));
    return MPages([MManga(name: res.body, link: "/show/1")], false);
  }

  @override
  Future<MPages> search(String query, int page, FilterList filterList) async {
    print("this must not break the connection");
    final res = await client.get(Uri.parse("${source.baseUrl}/search?q=$query"));
    final document = parseHtml(res.body);
    List<MManga> found = [];
    for (final item in document.select("a.show")) {
      MManga show = MManga();
      show.name = item.text;
      show.link = item.getHref;
      found.add(show);
    }
    return MPages(found, false);
  }

  @override
  Future<MManga> getDetail(String url) async {
    final res = await client.get(Uri.parse("${source.baseUrl}$url"));
    final data = json.decode(res.body);
    MManga show = MManga();
    show.name = data["name"];
    show.status = MStatus.ongoing;
    show.chapters = [MChapter(name: "Episode 1", url: data["episode"])];
    return show;
  }

  @override
  Future<List<MVideo>> getVideoList(String url) async {
    MVideo video = MVideo();
    video
      ..url = "${source.baseUrl}$url.mp4"
      ..originalUrl = "${source.baseUrl}$url.mp4"
      ..quality = "1080p"
      ..headers = {"Referer": "${source.baseUrl}/"};
    return [video];
  }

  @override
  Future<String> cleanHtmlContent(String html) async {
    endless();
    return html;
  }
}

int endless() {
  int count = 0;
  while (count >= 0) {
    count = count + 1;
  }
  return count;
}

TestSource main(MSource source) {
  return TestSource(source: source);
}

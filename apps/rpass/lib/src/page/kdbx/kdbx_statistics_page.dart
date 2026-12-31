import 'package:auto_route/auto_route.dart';
import 'package:flutter/material.dart';
import 'package:keepass_core/keepass_core.dart';

import '../../i18n.dart';
import '../../kdbx/kdbx.dart';
import '../../store/index.dart';
import '../../util/common.dart';
import '../../widget/extension_state.dart';
import '../../widget/kdbx_icon.dart';
import '../route.dart';

class KdbxStatisticsRoute extends PageRouteInfo<void> {
  const KdbxStatisticsRoute() : super(name);

  static const name = 'KdbxStatisticsRoute';
  static final PageInfo page = PageInfo(
    name,
    builder: (_) => const KdbxStatisticsPage(),
  );
}

class KdbxStatisticsPage extends StatefulWidget {
  const KdbxStatisticsPage({super.key});

  @override
  State<KdbxStatisticsPage> createState() => _KdbxStatisticsPageState();
}

class _KdbxStatisticsPageState extends State<KdbxStatisticsPage>
    with SecondLevelPageAutoBack<KdbxStatisticsPage>, KdbxProviderListener {
  Future<KdbxStatistics?>? _statistics;

  @override
  void initState() {
    super.initState();
    Store.kdbx.addListener(this);
    _readStatistics();
  }

  Future<void> _readStatistics() async {
    _statistics = Store.kdbx.kdbx != null
        ? Store.kdbx.kdbx!.getStatistics()
        : Future.value(null);
  }

  @override
  void onKdbxChanged(Kdbx? kdbx) {
    setState(() => _readStatistics());
  }

  @override
  void onKdbxSaved() {
    setState(() => _readStatistics());
  }

  Future<void> _showDetails(String title, List<Widget> children) async {
    showBottomSheetList(
      title: title,
      children: children,
      emptyPlaceholder: Center(child: Text(I18n.of(context)!.empty)),
    );
  }

  @override
  void dispose() {
    Store.kdbx.removeListener(this);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final t = I18n.of(context)!;

    return FutureBuilder<KdbxStatistics?>(
      future: _statistics,
      builder: (context, snapshot) {
        return Scaffold(
          appBar: AppBar(
            automaticallyImplyLeading: automaticallyImplyLeading,
            leading: autoBack(),
            title: Text(t.statistics),
          ),
          body: switch (snapshot.data) {
            final KdbxStatistics stats => _buildStatistics(context, stats),
            _ when snapshot.connectionState != ConnectionState.done => Center(
              child: CircularProgressIndicator(semanticsLabel: t.loading),
            ),
            _ => Center(
              child: Padding(
                padding: const EdgeInsets.all(16),
                child: Text(
                  t.throw_message(snapshot.error?.toString() ?? t.none),
                ),
              ),
            ),
          },
        );
      },
    );
  }

  Widget _buildStatistics(BuildContext context, KdbxStatistics stats) {
    final t = I18n.of(context)!;

    final summary = Store.kdbx.fieldSummary;
    const shape = RoundedRectangleBorder(
      borderRadius: BorderRadius.only(
        bottomLeft: Radius.circular(12.0),
        bottomRight: Radius.circular(12.0),
      ),
    );

    return ListView(
      padding: const EdgeInsets.all(6),
      children: [
        _cardColumn([
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            child: Row(
              children: [
                Text(
                  t.overview,
                  style: Theme.of(context).textTheme.titleMedium,
                ),
              ],
            ),
          ),

          ListTile(
            dense: true,
            title: Text(t.total_group),
            trailing: Text("${summary?.totalGroupCount ?? 0}"),
          ),

          ListTile(
            dense: true,
            title: Text(t.total_entry),
            trailing: Text("${summary?.totalEntryCount ?? 0}"),
          ),

          ListTile(
            dense: true,
            title: Text(t.expired_entry),
            trailing: Text("${stats.expiredEntries.length}"),
            onTap: () async {
              try {
                final entries = await Store.kdbx.kdbx!.getEntriesByUuid(
                  entries: stats.expiredEntries
                      .map((id) => (id, null))
                      .toList(),
                );
                _showDetails(t.expired_entry, [
                  for (final (item, historyId) in entries)
                    ListTile(
                      title: Text(item.getLabel()),
                      subtitle: Text(
                        (item.times.expiry ??
                                DateTime.fromMillisecondsSinceEpoch(0))
                            .toLocal()
                            .formatDate,
                      ),
                      leading: KdbxIconWidget(
                        kdbxIcon: KdbxIconWidgetData(
                          icon: item.icon ?? KdbxIconType.Key.toKdbxIcon(),
                          domain: item.getActualString(KdbxKeyCommon.URL),
                        ),
                        size: 24,
                      ),
                      onTap: () {
                        context.router.platformNavigate(
                          LookAccountRoute(id: item.id, historyId: historyId),
                        );
                      },
                    ),
                ]);
              } catch (e) {
                showError(e);
              }
            },
          ),

          ListTile(
            dense: true,
            shape: shape,
            title: Text(t.totp_entry),
            trailing: Text("${stats.otpEntries.length}"),
            onTap: () async {
              try {
                final entries = await Store.kdbx.kdbx!.getEntriesByUuid(
                  entries: stats.otpEntries.map((id) => (id, null)).toList(),
                );
                _showDetails(t.totp_entry, [
                  for (final (item, historyId) in entries)
                    ListTile(
                      title: Text(item.getLabel()),
                      leading: KdbxIconWidget(
                        kdbxIcon: KdbxIconWidgetData(
                          icon: item.icon ?? KdbxIconType.Key.toKdbxIcon(),
                          domain: item.getActualString(KdbxKeyCommon.URL),
                        ),
                        size: 24,
                      ),
                      onTap: () {
                        context.router.platformNavigate(
                          LookAccountRoute(id: item.id, historyId: historyId),
                        );
                      },
                    ),
                ]);
              } catch (e) {
                showError(e);
              }
            },
          ),
        ]),

        _cardColumn([
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            child: Row(
              children: [
                Text(
                  t.resources,
                  style: Theme.of(context).textTheme.titleMedium,
                ),
              ],
            ),
          ),
          ListTile(
            dense: true,
            title: Text(t.attachment),
            trailing: Text("${stats.attachments.length}"),
            onTap: () async {
              _showDetails(t.attachment, [
                for (final (item, references) in stats.attachments)
                  ListTile(
                    title: Text(t.attachment_name(item.id)),
                    subtitle: Text(
                      [
                        item.size < 1024
                            ? item.size.toStorageUnit(.B, 0)
                            : item.size.bytesToBestUnit,
                        if (item.fileType case final type?) type.mime,
                      ].join(' · '),
                    ),
                    trailing: Text("${references.length}"),
                    onTap: () async {
                      try {
                        final entries = await Store.kdbx.kdbx!.getEntriesByUuid(
                          entries: references,
                        );

                        _showDetails(t.references, [
                          for (final (item, historyId) in entries)
                            ListTile(
                              title: Text(item.getLabel()),
                              leading: KdbxIconWidget(
                                kdbxIcon: KdbxIconWidgetData(
                                  icon:
                                      item.icon ??
                                      KdbxIconType.Key.toKdbxIcon(),
                                  domain: item.getActualString(
                                    KdbxKeyCommon.URL,
                                  ),
                                ),
                                size: 24,
                              ),
                              onTap: () {
                                context.router.platformNavigate(
                                  LookAccountRoute(
                                    id: item.id,
                                    historyId: historyId,
                                  ),
                                );
                              },
                            ),
                        ]);
                      } catch (e) {
                        showError(e);
                      }
                    },
                    onLongPress: () {
                      showBinaryAction(
                        title: t.attachment_name(item.id),
                        attachment: item,
                        attachments: stats.attachments
                            .map((item) => item.$1)
                            .toList(),
                      );
                    },
                  ),
              ]);
            },
          ),

          ListTile(
            dense: true,
            shape: shape,
            title: Text(t.custom_icon),
            trailing: Text("${stats.customIcons.length}"),
            onTap: () {
              _showDetails(t.custom_icon, [
                for (final (id, references) in stats.customIcons)
                  ListTile(
                    title: Text(id),
                    leading: KdbxIconWidget(
                      kdbxIcon: KdbxIconWidgetData(icon: KdbxIcon.custom(id)),
                    ),
                    trailing: Text("${references.length}"),
                    onTap: () async {
                      try {
                        final List<GroupData> groups = [];
                        final List<(String, int?)> entries = [];
                        for (final (id, historyId) in references) {
                          if (Store.kdbx.getGroup(id) case final group?) {
                            groups.add(group);
                          } else {
                            entries.add((id, historyId));
                          }
                        }

                        final entries2 = await Store.kdbx.kdbx!
                            .getEntriesByUuid(entries: references);

                        _showDetails(t.references, [
                          for (final item in groups)
                            ListTile(
                              title: Text(item.name),
                              leading: KdbxIconWidget(
                                kdbxIcon: KdbxIconWidgetData(
                                  icon: KdbxIconType.Folder.toKdbxIcon(),
                                ),
                                size: 24,
                              ),
                              onTap: () {
                                context.router.platformNavigate(
                                  EditGroupPageRoute(id: item.id),
                                );
                              },
                            ),

                          for (final (item, historyId) in entries2)
                            ListTile(
                              title: Text(item.getLabel()),
                              leading: KdbxIconWidget(
                                kdbxIcon: KdbxIconWidgetData(
                                  icon: KdbxIconType.Key.toKdbxIcon(),
                                ),
                                size: 24,
                              ),
                              onTap: () {
                                context.router.platformNavigate(
                                  LookAccountRoute(
                                    id: item.id,
                                    historyId: historyId,
                                  ),
                                );
                              },
                            ),
                        ]);
                      } catch (e) {
                        showError(e);
                      }
                    },
                  ),
              ]);
            },
          ),
        ]),

        _cardColumn([
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            child: Row(
              children: [
                Text(
                  t.password,
                  style: Theme.of(context).textTheme.titleMedium,
                ),
              ],
            ),
          ),

          ListTile(
            dense: true,
            title: Text(t.reused_passwords),
            trailing: Text("${stats.reusedPasswordEntries.length}"),
            onTap: () async {
              _showDetails(t.reused_passwords, [
                for (final (index, references)
                    in stats.reusedPasswordEntries.indexed)
                  ListTile(
                    title: Text("${t.reused_passwords} #$index"),
                    leading: Text("${references.length}"),
                    onTap: () async {
                      try {
                        final entries = await Store.kdbx.kdbx!.getEntriesByUuid(
                          entries: references
                              .map((item) => (item, null))
                              .toList(),
                        );

                        _showDetails(t.references, [
                          for (final (item, historyId) in entries)
                            ListTile(
                              title: Text(item.getLabel()),
                              leading: KdbxIconWidget(
                                kdbxIcon: KdbxIconWidgetData(
                                  icon:
                                      item.icon ??
                                      KdbxIconType.Key.toKdbxIcon(),
                                  domain: item.getActualString(
                                    KdbxKeyCommon.URL,
                                  ),
                                ),
                                size: 24,
                              ),
                              onTap: () {
                                context.router.platformNavigate(
                                  LookAccountRoute(
                                    id: item.id,
                                    historyId: historyId,
                                  ),
                                );
                              },
                            ),
                        ]);
                      } catch (e) {
                        showError(e);
                      }
                    },
                  ),
              ]);
            },
          ),

          ListTile(
            dense: true,
            title: Text(t.short_passwords),
            trailing: Text("${stats.shortPasswordEntries.length}"),
            onTap: () async {
              try {
                final entries = await Store.kdbx.kdbx!.getEntriesByUuid(
                  entries: stats.shortPasswordEntries
                      .map((id) => (id, null))
                      .toList(),
                );
                _showDetails(t.short_passwords, [
                  for (final (item, historyId) in entries)
                    ListTile(
                      title: Text(item.getLabel()),
                      leading: KdbxIconWidget(
                        kdbxIcon: KdbxIconWidgetData(
                          icon: item.icon ?? KdbxIconType.Key.toKdbxIcon(),
                          domain: item.getActualString(KdbxKeyCommon.URL),
                        ),
                        size: 24,
                      ),
                      onTap: () {
                        context.router.platformNavigate(
                          LookAccountRoute(id: item.id, historyId: historyId),
                        );
                      },
                    ),
                ]);
              } catch (e) {
                showError(e);
              }
            },
          ),

          ListTile(
            dense: true,
            shape: shape,
            title: Text(t.weak_passwords),
            trailing: Text("${stats.weakPasswordEntries.length}"),
            onTap: () async {
              try {
                final entries = await Store.kdbx.kdbx!.getEntriesByUuid(
                  entries: stats.weakPasswordEntries
                      .map((id) => (id, null))
                      .toList(),
                );
                _showDetails(t.weak_passwords, [
                  for (final (item, historyId) in entries)
                    ListTile(
                      title: Text(item.getLabel()),
                      leading: KdbxIconWidget(
                        kdbxIcon: KdbxIconWidgetData(
                          icon: item.icon ?? KdbxIconType.Key.toKdbxIcon(),
                          domain: item.getActualString(KdbxKeyCommon.URL),
                        ),
                        size: 24,
                      ),
                      onTap: () {
                        context.router.platformNavigate(
                          LookAccountRoute(id: item.id, historyId: historyId),
                        );
                      },
                    ),
                ]);
              } catch (e) {
                showError(e);
              }
            },
          ),
        ]),

        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 16),
          child: Text(t.statistics_scope),
        ),
      ],
    );
  }

  Widget _cardColumn(List<Widget> children) {
    return Card(
      margin: const EdgeInsets.all(6),
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.all(Radius.circular(12.0)),
      ),
      child: Column(children: children),
    );
  }
}

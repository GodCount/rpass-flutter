import 'package:auto_route/auto_route.dart';
import 'package:flutter/material.dart';
import 'package:flutter_context_menu/flutter_context_menu.dart';
import 'package:keepass_core/keepass_core.dart';

import '../../i18n.dart';
import '../../kdbx/icons.dart';
import '../../store/index.dart';
import '../../util/common.dart';
import '../../util/route.dart';
import '../../widget/kdbx_icon.dart';
import '../../widget/extension_state.dart';
import '../route.dart';
import 'route_wrap.dart';

class _GroupsArgs extends PageRouteArgs {
  _GroupsArgs({super.key});
}

class GroupsRoute extends PageRouteInfo<_GroupsArgs> {
  GroupsRoute({Key? key}) : super(name, args: _GroupsArgs(key: key));

  static const name = "GroupsRoute";

  static final PageInfo page = PageInfo(
    name,
    builder: (data) {
      final args = data.argsAs<_GroupsArgs>(orElse: () => _GroupsArgs());
      return GroupsPage(key: args.key);
    },
  );
}

class GroupsPage extends StatefulWidget {
  const GroupsPage({super.key});

  @override
  State<GroupsPage> createState() => _GroupsPageState();
}

class _GroupsPageState extends State<GroupsPage>
    with
        AutomaticKeepAliveClientMixin,
        KdbxProviderListener,
        NavigationHistoryObserver {
  @override
  bool get wantKeepAlive => true;

  String? _selectUuid;

  @override
  Future<void> onKdbxSaved() async {
    setState(() {});
  }

  @override
  void initState() {
    Store.kdbx.addListener(this);
    onKdbxSaved();
    super.initState();
  }

  @override
  void didNavigationHistory() {
    if (context.topRoute.name == ManageGroupEntryRoute.name ||
        context.topRoute.name == EditGroupPageRoute.name) {
      final uuid = context.topRoute.inheritedPathParams.optString("uuid");

      if (uuid != _selectUuid) {
        setState(() {
          _selectUuid = uuid;
        });
      }
    } else if (_selectUuid != null) {
      setState(() {
        _selectUuid = null;
      });
    }
  }

  @override
  void dispose() {
    Store.kdbx.removeListener(this);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    super.build(context);
    return isDesktop ? RouteWrap(child: _buildMobile()) : _buildMobile();
  }

  Widget _buildMobile() {
    final t = I18n.of(context)!;

    final groups = Store.kdbx.groups;

    return Scaffold(
      appBar: AppBar(
        automaticallyImplyLeading: false,
        title: Text(t.group),
        actionsPadding: const EdgeInsets.only(right: 6),
        actions: isDesktop
            ? [
                IconButton(
                  onPressed: () => context.router.push(EditGroupPageRoute()),
                  icon: const Icon(Icons.add),
                ),
              ]
            : null,
      ),
      body: ListView.builder(
        itemBuilder: (context, i) {
          return _GroupsItem(
            kdbxGroup: groups[i],
            selected: groups[i].id == _selectUuid,
          );
        },
        itemCount: groups.length,
      ),
      floatingActionButton: isMobile
          ? FloatingActionButton(
              onPressed: () => context.router.push(EditGroupPageRoute()),
              shape: const RoundedRectangleBorder(
                borderRadius: BorderRadius.all(Radius.circular(56 / 2)),
              ),
              child: const Icon(Icons.group_add_rounded),
            )
          : null,
    );
  }
}

class _GroupsItem extends StatefulWidget {
  const _GroupsItem({required this.kdbxGroup, required this.selected});

  final GroupData kdbxGroup;
  final bool selected;

  @override
  State<_GroupsItem> createState() => _GroupsItemState();
}

class _GroupsItemState extends State<_GroupsItem>
    with NavigationHistoryObserver<_GroupsItem> {
  bool _showMenu = false;

  void _kdbxGroupDelete(GroupData kdbxGroup) async {
    final t = I18n.of(context)!;

    if (await showConfirmDialog(title: t.delete, message: t.is_move_recycle)) {
      await kdbxAction(KdbxAction.move2Trash([kdbxGroup.id]));
    }
  }

  @override
  void didUpdateWidget(covariant _GroupsItem oldWidget) {
    if (oldWidget.selected != widget.selected ||
        oldWidget.kdbxGroup.id != widget.kdbxGroup.id) {
      setState(() {});
    }

    super.didUpdateWidget(oldWidget);
  }

  @override
  Widget build(BuildContext context) {
    final kdbxGroup = widget.kdbxGroup;
    return CustomContextMenuRegion<MyContextMenuItem>(
      enabled: isDesktop,
      onItemSelected: (type) {
        setState(() {
          _showMenu = false;
        });
        if (type == null) {
          return;
        }
        switch (type) {
          case SearchContextMenuItem():
            context.router.navigate(
              PasswordsRoute(search: 'g:"${kdbxGroup.name}"'),
            );
            break;
          case ModifyContextMenuItem():
            context.router.platformNavigate(
              EditGroupPageRoute(id: kdbxGroup.id),
            );
            break;
          case DeleteContextMenuItem():
            _kdbxGroupDelete(kdbxGroup);
            break;
          default:
            break;
        }
      },
      builder: (context) {
        final t = I18n.of(context)!;

        setState(() {
          _showMenu = true;
        });

        return ContextMenu(
          entries: [
            MenuItem(
              label: t.search,
              icon: Icons.search,
              value: MyContextMenuItem.search(),
            ),
            MenuItem(
              label: t.modify,
              icon: Icons.edit,
              value: MyContextMenuItem.modify(),
            ),
            const MenuDivider(),
            MenuItem(
              label: t.delete,
              enabled: kdbxGroup.parent != null,
              icon: Icons.delete,
              value: MyContextMenuItem.delete(),
              color: Theme.of(context).colorScheme.error,
            ),
          ],
        );
      },
      child: ListTile(
        selected: widget.selected || _showMenu,
        isThreeLine: true,
        leading: KdbxIconWidget(
          kdbxIcon: KdbxIconWidgetData(
            icon: kdbxGroup.icon ?? KdbxIconType.Folder.toKdbxIcon(),
          ),
          size: 24,
        ),
        title: Text(
          kdbxGroup.name,
          maxLines: 3,
          overflow: TextOverflow.ellipsis,
        ),
        subtitle: Padding(
          padding: const EdgeInsets.only(left: 6),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                kdbxGroup.notes ?? "",
                maxLines: 3,
                overflow: TextOverflow.ellipsis,
              ),
              Align(
                alignment: Alignment.centerRight,
                child: Text(
                  (kdbxGroup.times.creation ??
                          DateTime.fromMillisecondsSinceEpoch(0))
                      .toLocal()
                      .formatDate,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
          ),
        ),
        onTap: () {
          context.router.platformNavigate(
            ManageGroupEntryRoute(id: kdbxGroup.id),
          );
        },
        onLongPress: isMobile
            ? () => showKdbxGroupAction(
                kdbxGroup.name,
                onSearchTap: () {
                  context.router.navigate(
                    PasswordsRoute(search: 'g:"${kdbxGroup.name}"'),
                  );
                },
                onModifyTap: () => context.router.platformNavigate(
                  EditGroupPageRoute(id: kdbxGroup.id),
                ),
                onDeleteTap: kdbxGroup.parent != null
                    ? () => _kdbxGroupDelete(kdbxGroup)
                    : null,
              )
            : null,
      ),
    );
  }
}

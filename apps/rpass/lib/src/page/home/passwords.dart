import 'package:animations/animations.dart';
import 'package:auto_route/auto_route.dart';
import 'package:common_native_channel/common_native_channel.dart';
import 'package:flutter/material.dart';
import 'package:flutter_context_menu/flutter_context_menu.dart';
import 'package:keepass_core/keepass_core.dart';

import '../../i18n.dart';
import '../../kdbx/kdbx.dart';
import '../../store/index.dart';
import '../../util/common.dart';
import '../../util/route.dart';
import '../../widget/common.dart';
import '../../widget/kdbx_icon.dart';
import '../password/edit_account.dart';
import '../password/look_account.dart';
import 'route_wrap.dart';
import '../../widget/extension_state.dart';

class _PasswordsArgs extends PageRouteArgs {
  _PasswordsArgs({super.key, this.search});
  final String? search;
}

class PasswordsRoute extends PageRouteInfo<_PasswordsArgs> {
  PasswordsRoute({Key? key, String? search})
    : super(
        name,
        args: _PasswordsArgs(key: key, search: search),
        rawQueryParams: {"search": search},
      );

  static const name = "PasswordsRoute";

  static final PageInfo page = PageInfo(
    name,
    builder: (data) {
      final args = data.argsAs<_PasswordsArgs>(
        orElse: () =>
            _PasswordsArgs(search: data.queryParams.optString("search")),
      );
      return PasswordsPage(key: args.key, search: args.search);
    },
  );
}

class PasswordsPage extends StatefulWidget {
  const PasswordsPage({super.key, this.search});

  final String? search;

  @override
  State<PasswordsPage> createState() => _PasswordsPageState();
}

class _PasswordsPageState extends State<PasswordsPage>
    with
        AutomaticKeepAliveClientMixin,
        NavigationHistoryObserver<PasswordsPage>,
        KdbxProviderListener {
  final TextEditingController _searchController = TextEditingController();
  final FocusNode _searchFocusNode = FocusNode();

  @override
  bool get wantKeepAlive => true;

  final List<EntryData> _totalEntry = [];

  @override
  void didUpdateWidget(covariant PasswordsPage oldWidget) {
    if (widget.search != null && oldWidget.search != widget.search) {
      _searchController.text = widget.search!;
    }
    super.didUpdateWidget(oldWidget);
  }

  @override
  void initState() {
    Store.kdbx.addListener(this);
    _searchController.addListener(_searchAccounts);
    _searchAccounts().then((_) {
      if (Store.settings.startFocusSreach && _totalEntry.length > 3) {
        Future.delayed(Duration(milliseconds: 150)).then((_) {
          _searchFocusNode.requestFocus();
        });
      }
    });

    super.initState();
  }

  @override
  void didNavigationHistory() async {
    final kdbxController = Store.kdbx;
    if (context.topRoute.name == LookAccountRoute.name ||
        context.topRoute.name == EditAccountRoute.name) {
      final uuid = context.topRoute.inheritedPathParams.optString("uuid");
      kdbxController.setSelectedKdbxEntry(uuid);
    } else if (kIsMobile) {
      kdbxController.setSelectedKdbxEntry(null);
    } else if (context.router.isPathActive("/passwords/empty")) {
      kdbxController.setSelectedKdbxEntry(null);
    }
  }

  void _entryTemplates(ValueChanged<(String?, String?)> onCallback) async {
    final t = I18n.of(context)!;
    final templatesGroup = Store.kdbx.meta?.entryTemplatesGroup;
    if (templatesGroup == null) return;

    try {
      final templates = await Store.kdbx.kdbx!.getEntries(
        groupId: templatesGroup,
      );

      showBottomSheetList(
        title: t.template,
        actions: [
          IconButton(
            tooltip: t.add_template,
            onPressed: () {
              context.router.pop();
              onCallback((null, templatesGroup));
            },
            icon: const Icon(Icons.add),
          ),
        ],
        children: templates.map((item) {
          return ListTile(
            title: Text(item.getLabel()),
            onTap: () {
              context.router.pop();
              onCallback((item.id, Store.kdbx.rootGroup().id));
            },
          );
        }).toList(),
        emptyPlaceholder: Center(
          child: Opacity(opacity: .5, child: Text(t.template_group_empty)),
        ),
      );
    } catch (e, s) {
      showError(e, s);
    }
  }

  @override
  void dispose() {
    _searchController.dispose();
    _searchFocusNode.dispose();
    Store.kdbx.removeListener(this);
    _totalEntry.clear();
    super.dispose();
  }

  @override
  void onKdbxSaved() {
    _searchAccounts();
  }

  Future<void> _searchAccounts() async {
    _totalEntry.clear();
    final kdbx = Store.kdbx.kdbx!;

    _totalEntry.addAll(await kdbx.getEntries(sreach: _searchController.text));
    setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    super.build(context);
    return isDesktop ? RouteWrap(child: _buildDesktop()) : _buildMobile();
  }

  Widget _buildMobile() {
    final kdbxController = Store.kdbx;

    final mainColor = Theme.of(context).colorScheme.primaryContainer;

    String? templateId;
    String? defaultGroupId;

    return Scaffold(
      appBar: AppBar(
        automaticallyImplyLeading: false,
        title: _AppBarTitleToSearch(
          controller: _searchController,
          focusNode: _searchFocusNode,
          itemCount:
              kdbxController.fieldSummary?.totalEntryCount ??
              _totalEntry.length,
          matchCount: _searchController.text.isNotEmpty
              ? _totalEntry.length
              : 0,
        ),
      ),
      body: ListView.separated(
        shrinkWrap: true,
        padding: const EdgeInsets.all(12),
        itemCount: _totalEntry.length,
        separatorBuilder: (context, index) {
          return const SizedBox(height: 12);
        },
        itemBuilder: (context, index) {
          return _OpenContainerPasswordItem(kdbxEntry: _totalEntry[index]);
        },
      ),
      floatingActionButton: OpenContainer(
        transitionType: ContainerTransitionType.fade,
        transitionDuration: const Duration(milliseconds: 600),
        openColor: mainColor,
        closedColor: mainColor,
        middleColor: mainColor,
        openBuilder: (BuildContext context, VoidCallback _) {
          return EditAccountPage(
            id: templateId,
            defaultGroupId: defaultGroupId,
            clone: true,
          );
        },
        closedElevation: 6.0,
        closedShape: const RoundedRectangleBorder(
          borderRadius: BorderRadius.all(Radius.circular(56 / 2)),
        ),
        closedBuilder: (BuildContext context, VoidCallback openContainer) {
          return SizedBox(
            width: 56,
            height: 56,
            child: InkWell(
              onTap: openContainer,
              onLongPress: () {
                _entryTemplates((value) {
                  templateId = value.$1;
                  defaultGroupId = value.$2;
                  openContainer();
                });
              },
              child: const Icon(Icons.add),
            ),
          );
        },
      ),
    );
  }

  Widget _buildDesktop() {
    final t = I18n.of(context)!;

    return Scaffold(
      appBar: AppBar(
        automaticallyImplyLeading: false,
        titleSpacing: 6,
        title: Padding(
          padding: const EdgeInsets.only(left: 12),
          child: TextField(
            controller: _searchController,
            focusNode: _searchFocusNode,
            cursorHeight: 16,
            style: Theme.of(context).textTheme.bodyMedium,
            decoration: InputDecoration(
              border: const OutlineInputBorder(),
              isCollapsed: true,
              contentPadding: const EdgeInsets.symmetric(
                horizontal: 4,
                vertical: 12,
              ),
              hintText: t.search,
              prefixIcon: Padding(
                padding: const EdgeInsets.only(left: 6),
                child: IconButton(
                  iconSize: 16,
                  padding: const EdgeInsets.all(4),
                  onPressed: showSearchHelpDialog,
                  icon: const Icon(Icons.help_outline_rounded, size: 16),
                ),
              ),
              prefixIconConstraints: const BoxConstraints(
                minWidth: 30,
                maxWidth: 30,
                minHeight: 24,
                maxHeight: 24,
              ),
              suffixIcon: Padding(
                padding: const EdgeInsets.only(right: 6),
                child: _searchController.text.isNotEmpty
                    ? IconButton(
                        iconSize: 16,
                        padding: const EdgeInsets.all(4),
                        onPressed: () {
                          _searchController.text = "";
                        },
                        icon: const Icon(Icons.close, size: 16),
                      )
                    : null,
              ),
              suffixIconConstraints: const BoxConstraints(
                minWidth: 30,
                maxWidth: 30,
                minHeight: 24,
                maxHeight: 24,
              ),
            ),
          ),
        ),
        actionsPadding: const EdgeInsets.only(right: 6),
        actions: [
          IconButton(
            onPressed: () {
              context.router.platformNavigate(EditAccountRoute());
            },
            onLongPress: () {
              _entryTemplates((value) {
                context.router.platformNavigate(
                  EditAccountRoute(
                    id: value.$1,
                    defaultGroupId: value.$2,
                    clone: true,
                  ),
                );
              });
            },
            icon: const Icon(Icons.add),
          ),
        ],
      ),
      body: ListView.separated(
        shrinkWrap: true,
        padding: const EdgeInsets.all(12),
        itemCount: _totalEntry.length,
        separatorBuilder: (context, index) {
          return const SizedBox(height: 12);
        },
        itemBuilder: (context, index) {
          return _PasswordItem(
            kdbxEntry: _totalEntry[index],
            onTap: () {
              context.router.platformNavigate(
                LookAccountRoute(id: _totalEntry[index].id),
              );
            },
          );
        },
      ),
    );
  }
}

class _AppBarTitleToSearch extends StatefulWidget {
  const _AppBarTitleToSearch({
    required this.controller,
    required this.focusNode,
    required this.itemCount,
    required this.matchCount,
  });

  final TextEditingController controller;
  final FocusNode focusNode;
  final int itemCount;
  final int matchCount;

  @override
  State<_AppBarTitleToSearch> createState() => _AppBarTitleToSearchState();
}

class _AppBarTitleToSearchState extends State<_AppBarTitleToSearch> {
  bool _hasFocus = false;

  @override
  void initState() {
    super.initState();
    widget.focusNode.addListener(() {
      if (!widget.focusNode.hasFocus && _hasFocus) {
        setState(() {
          _hasFocus = false;
        });
      } else if (widget.focusNode.hasFocus) {
        setState(() {
          _hasFocus = true;
        });
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final t = I18n.of(context)!;

    return GestureDetector(
      onTap: () {
        setState(() {
          _hasFocus = true;
        });
      },
      child: TextField(
        controller: widget.controller,
        focusNode: widget.focusNode,
        ignorePointers: !_hasFocus && widget.controller.text.isEmpty,
        style: Theme.of(context).textTheme.bodySmall,
        keyboardType: .text,
        textInputAction: .search,
        decoration: InputDecoration(
          border: InputBorder.none,
          labelStyle: !_hasFocus
              ? Theme.of(context).textTheme.titleLarge
              : null,
          label: AnimatedAlign(
            alignment: _hasFocus ? Alignment.centerLeft : Alignment.center,
            duration: const Duration(milliseconds: 300),
            curve: Curves.easeInBack,
            onEnd: () {
              if (_hasFocus) {
                widget.focusNode.requestFocus();
              }
            },
            child: _hasFocus || widget.controller.text.isNotEmpty
                ? Text(
                    t.search_match_count(widget.matchCount, widget.itemCount),
                  )
                : Text(t.password),
          ),
          prefixIcon: IconButton(
            onPressed: showSearchHelpDialog,
            icon: AnimatedOpacity(
              opacity: _hasFocus ? 1 : 0,
              duration: const Duration(milliseconds: 300),
              child: const Icon(Icons.help_outline_rounded),
            ),
          ),
          suffixIcon: IconButton(
            onPressed: () {
              if (widget.controller.text.isNotEmpty) {
                widget.controller.clear();
              } else {
                widget.focusNode.unfocus();
              }
            },
            icon: AnimatedIconSwitcher(
              icon: !_hasFocus && widget.controller.text.isEmpty
                  ? const Icon(Icons.search_rounded, key: ValueKey(1))
                  : widget.controller.text.isNotEmpty
                  ? const Icon(Icons.close, key: ValueKey(2))
                  : const Icon(Icons.arrow_downward_rounded, key: ValueKey(3)),
            ),
          ),
        ),
      ),
    );
  }
}

class _OpenContainerPasswordItem extends StatelessWidget {
  const _OpenContainerPasswordItem({required this.kdbxEntry});

  final EntryData kdbxEntry;

  @override
  Widget build(BuildContext context) {
    final mainColor = Theme.of(context).colorScheme.surfaceContainerLow;

    bool isLogPress = false;

    return OpenContainer(
      transitionType: ContainerTransitionType.fade,
      transitionDuration: const Duration(milliseconds: 600),
      tappable: false,
      openColor: mainColor,
      closedColor: mainColor,
      middleColor: mainColor,
      openBuilder: (BuildContext context, VoidCallback _) {
        return isLogPress
            ? EditAccountPage(id: kdbxEntry.id)
            : LookAccountPage(id: kdbxEntry.id);
      },
      closedElevation: 4,
      closedShape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.all(Radius.circular(12.0)),
      ),
      closedBuilder: (BuildContext context, VoidCallback openContainer) {
        return _PasswordItem(
          kdbxEntry: kdbxEntry,
          onTap: () {
            isLogPress = false;
            openContainer();
          },
          onLongPress: () {
            isLogPress = true;
            openContainer();
          },
        );
      },
    );
  }
}

class _PasswordItem extends StatefulWidget {
  const _PasswordItem({required this.kdbxEntry, this.onTap, this.onLongPress});

  final EntryData kdbxEntry;
  final GestureTapCallback? onTap;
  final GestureLongPressCallback? onLongPress;

  @override
  State<_PasswordItem> createState() => _PasswordItemState();
}

class _PasswordItemState extends State<_PasswordItem>
    with PrevFocusWindowListener {
  bool _showMenu = false;

  @override
  void initState() {
    prevFocusWindow.addListener(this);
    super.initState();
  }

  @override
  void onWindowChange(String? name) {
    setState(() {});
  }

  void _deletePassword() async {
    final t = I18n.of(context)!;
    if (await showConfirmDialog(title: t.delete, message: t.is_move_recycle)) {
      await kdbxAction(KdbxAction.move2Trash([widget.kdbxEntry.id]));
    }
  }

  @override
  void dispose() {
    prevFocusWindow.removeListener(this);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final t = I18n.of(context)!;
    final kdbxController = Store.kdbx;

    final kdbxEntry = widget.kdbxEntry;

    final selected = kdbxController.selectedKdbxEntry == widget.kdbxEntry.id;

    final groupData = kdbxController.getGroup(widget.kdbxEntry.parent);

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
          case EditContextMenuItem():
            context.router.platformNavigate(EditAccountRoute(id: kdbxEntry.id));
            break;
          case CopyContextMenuItem(kdbxKey: final kdbxKey):
            writeClipboard(
              kdbxKey != null
                  ? kdbxEntry.getActualString(kdbxKey) ?? ''
                  : kdbxEntry.copyBasicString(),
            );
            break;
          case AutoFillContextMenuItem(kdbxKey: final kdbxKey):
            autoFill(widget.kdbxEntry.id, kdbxKey);
            break;
          case DeleteContextMenuItem():
            _deletePassword();
            break;
          default:
            break;
        }
      },
      builder: (context) {
        setState(() {
          _showMenu = true;
        });

        return ContextMenu(
          entries: [
            MenuItem(
              label: t.edit_account,
              icon: Icons.edit,
              enabled:
                  context.topRoute.name != EditAccountRoute.name || !selected,
              value: MyContextMenuItem.edit(),
            ),
            const MenuDivider(),
            MenuItem(
              enabled: prevFocusWindow.isTargetWindowExist,
              label:
                  "${t.auto_fill}${prevFocusWindow.isTargetWindowExist ? " (${prevFocusWindow.targetWindowName})" : ""}",
              icon: Icons.ads_click,
              value: MyContextMenuItem.autoFill(),
            ),
            MenuItem.submenu(
              label: t.auto_fill_specified_field,
              enabled: prevFocusWindow.isTargetWindowExist,
              items: MyContextMenuItem.buildSubmenuAutoFill(context, kdbxEntry),
            ),
            MenuItem(
              label: t.copy,
              icon: Icons.copy,
              value: MyContextMenuItem.copy(),
            ),
            MenuItem.submenu(
              label: t.copy_specified_field,
              items: MyContextMenuItem.buildSubmenuCopy(context, kdbxEntry),
            ),
            const MenuDivider(),
            MenuItem(
              label: t.delete,
              icon: Icons.delete,
              value: MyContextMenuItem.delete(),
              color: Theme.of(context).colorScheme.error,
            ),
          ],
        );
      },
      child: ListTile(
        isThreeLine: true,
        shape: const RoundedRectangleBorder(
          borderRadius: BorderRadius.all(Radius.circular(8.0)),
        ),
        selected: selected || _showMenu,
        leading: Padding(
          padding: const EdgeInsets.only(top: 6),
          child: KdbxIconWidget(
            kdbxIcon: KdbxIconWidgetData(
              icon: kdbxEntry.icon ?? KdbxIconType.Key.toKdbxIcon(),
              domain: kdbxEntry.getActualString(KdbxKeyCommon.URL),
            ),
            size: 24,
          ),
        ),
        title: Text(
          kdbxEntry.isExpiry()
              ? "${kdbxEntry.getNonNullString(KdbxKeyCommon.TITLE)} (${t.expires})"
              : kdbxEntry.getNonNullString(KdbxKeyCommon.TITLE),
          style: kdbxEntry.isExpiry()
              ? Theme.of(context).textTheme.titleLarge?.copyWith(
                  color: Theme.of(context).colorScheme.error,
                )
              : Theme.of(context).textTheme.titleLarge,
          overflow: TextOverflow.ellipsis,
        ),
        subtitle: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(
              padding: const EdgeInsets.only(left: 6),
              child: Text(
                kdbxEntry.getNonNullString(KdbxKeyCommon.URL),
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ),
            _subtitleText(
              t.account_ab,
              kdbxEntry.getNonNullString(KdbxKeyCommon.USER_NAME),
            ),
            _subtitleText(
              t.email_ab,
              kdbxEntry.getNonNullString(KdbxKeyCommon.EMAIL),
            ),
            _subtitleText(t.label_ab, kdbxEntry.tags.join(", ")),
            Align(
              alignment: Alignment.centerRight,
              child: Text(
                groupData?.name ?? '',
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
        onTap: widget.onTap,
        onLongPress: widget.onLongPress,
      ),
    );
  }

  Widget _subtitleText(String subLabel, String text) {
    return RichText(
      overflow: TextOverflow.ellipsis,
      text: TextSpan(
        style: Theme.of(context).textTheme.titleMedium,
        text: "$subLabel ",
        children: [
          TextSpan(style: Theme.of(context).textTheme.bodyMedium, text: text),
        ],
      ),
    );
  }
}

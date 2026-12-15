import 'package:flutter/material.dart';
import 'package:keepass_core/keepass_core.dart';

import '../kdbx/icons.dart';
import '../store/index.dart';
import '../util/cache_network_image.dart';
import '../util/common.dart';
import '../util/fetch_favicon.dart';

class KdbxIconWidgetData {
  KdbxIconWidgetData({required this.icon, this.source, String? domain})
    : domain = domain != null ? domain.simpleToDomain().toLowerCase() : domain;

  final KdbxIcon icon;
  // TODO! url 现在是支持复数个了 KdbxKeyURLS favicon 需要兼容
  final String? domain;
  final FaviconSource? source;

  KdbxIconWidgetData copyWith({
    KdbxIcon? icon,
    FaviconSource? source,
    String? domain,
  }) {
    return KdbxIconWidgetData(
      icon: icon ?? this.icon,
      source: source ?? this.source,
      domain: domain ?? this.domain,
    );
  }

  @override
  int get hashCode =>
      Object.hash(icon.hashCode, domain.hashCode, source.hashCode);

  @override
  bool operator ==(Object other) {
    return identical(this, other) ||
        (other is KdbxIconWidgetData &&
            other.icon == icon &&
            other.domain == domain &&
            other.source == source);
  }
}

class KdbxIconWidget extends StatefulWidget {
  const KdbxIconWidget({
    super.key,
    required this.kdbxIcon,
    this.size = 32,
    this.onError,
  });

  final KdbxIconWidgetData kdbxIcon;
  final double size;
  final ImageErrorListener? onError;

  @override
  State<StatefulWidget> createState() => _KdbxIconWidgetState();
}

class _KdbxIconWidgetState extends State<KdbxIconWidget> {
  @override
  void didUpdateWidget(covariant KdbxIconWidget oldWidget) {
    if (widget.kdbxIcon != oldWidget.kdbxIcon ||
        widget.size != oldWidget.size) {
      setState(() {});
    }
    super.didUpdateWidget(oldWidget);
  }

  @override
  Widget build(BuildContext context) {
    int iconIndex = 2;

    if (widget.kdbxIcon.icon is KdbxIcon_Custom) {
      final icon = widget.kdbxIcon.icon as KdbxIcon_Custom;
      final data =
          icon.field1 ?? Store.kdbx.fieldSummary?.customIcons[icon.field0];
      if (data != null) {
        return Image.memory(
          data,
          width: widget.size,
          height: widget.size,
          errorBuilder: (context, error, stackTrace) {
            return Icon(KdbxIcon2Material.to(2)!, size: widget.size);
          },
        );
      }
    } else if (widget.kdbxIcon.icon is KdbxIcon_BuiltIn) {
      final icon = widget.kdbxIcon.icon as KdbxIcon_BuiltIn;
      iconIndex = icon.field0;
    }

    final faviconSource =
        widget.kdbxIcon.source ?? Store.settings.faviconSource;

    final icon = Icon(
      KdbxIcon2Material.to(iconIndex) ?? KdbxIcon2Material.to(2),
      size: widget.size,
    );

    if (widget.kdbxIcon.domain == null ||
        widget.kdbxIcon.domain!.isEmpty ||
        faviconSource == null) {
      return icon;
    }

    return Image(
      image: CacheNetworkImage(
        widget.kdbxIcon.domain!,
        fetchNetworkImage: FetchFavicon(faviconSource),
        onError: widget.onError,
      ),
      width: widget.size,
      height: widget.size,
      loadingBuilder: (context, child, loadingProgress) {
        return AnimatedSwitcher(
          duration: const Duration(milliseconds: 120),
          switchInCurve: Curves.easeIn,
          switchOutCurve: Curves.easeOut,
          transitionBuilder: (child, animation) {
            return FadeTransition(opacity: animation, child: child);
          },
          child:
              child is Semantics &&
                  child.child is RawImage &&
                  (child.child! as RawImage).image != null
              ? child
              : icon,
        );
      },
      errorBuilder: (context, error, stackTrace) {
        return icon;
      },
    );
  }
}

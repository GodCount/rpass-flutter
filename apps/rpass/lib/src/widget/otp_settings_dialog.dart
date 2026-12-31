import 'package:auto_route/auto_route.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:keepass_core/keepass_core.dart';

import '../i18n.dart';

class OTPSettingsDialog extends StatefulWidget {
  const OTPSettingsDialog({super.key, this.otp, required this.onResult});

  final String? otp;
  final FormFieldSetter<String> onResult;

  static Future<String?> openDialog(BuildContext context, {String? otp}) async {
    final result = await showDialog<String>(
      context: context,
      builder: (context) {
        return OTPSettingsDialog(
          otp: otp,
          onResult: (value) {
            context.router.pop(value);
          },
        );
      },
    );
    return result;
  }

  @override
  State<OTPSettingsDialog> createState() => _OTPSettingsDialogState();
}

class _OTPSettingsDialogState extends State<OTPSettingsDialog> {
  late final TextEditingController _secretController;
  late final TextEditingController _urlController;
  late final TextEditingController _periodController;
  late final TextEditingController _digitsController;

  Totp? _parsed;
  TOTPKind _kind = TOTPKind.rfc6238;
  TOTPAlgorithm _algorithm = TOTPAlgorithm.sha1;

  String? _errorText;

  bool get _customEnabled => _kind == TOTPKind.custom;

  @override
  void initState() {
    super.initState();
    _secretController = TextEditingController();
    _urlController = TextEditingController();
    _periodController = TextEditingController(text: "30");
    _digitsController = TextEditingController(text: "6");

    final initial = widget.otp?.trim();

    if (initial != null && initial.startsWith("otpauth://")) {}

    if (initial != null && initial.isNotEmpty) {
      if (initial.startsWith("otpauth://")) {
        _onChanged(url: initial);
      } else {
        _onChanged(secret: initial);
      }
    }
  }

  void _onChanged({
    String? secret,
    String? url,
    TOTPAlgorithm? algorithm,
    int? period,
    int? digits,
  }) {
    _errorText = null;

    try {
      if (url != null || (_parsed == null && secret != null)) {
        _parsed = Totp.parse(value: url ?? secret!);
      } else if (_parsed case final parsed?) {
        _parsed = parsed.copy(
          secret: secret,
          algorithm: algorithm,
          period: period,
          digits: digits,
        );
      }

      if (_parsed case final parsed?) {
        _kind = parsed.kind;
        _algorithm = parsed.algorithm;
        _secretController.text = parsed.getSecret();
      }
    } catch (e) {
      _errorText = e.toString();
    }

    setState(() {});
  }

  @override
  void dispose() {
    _secretController.dispose();
    _urlController.dispose();
    _periodController.dispose();
    _digitsController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final t = I18n.of(context)!;

    return AlertDialog(
      title: Text(t.otp_settings),
      contentPadding: const EdgeInsets.fromLTRB(24, 20, 24, 8),
      content: SizedBox(
        width: 360,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Padding(
                padding: const EdgeInsets.only(bottom: 12),
                child: TextField(
                  controller: _secretController,
                  onEditingComplete: () =>
                      _onChanged(secret: _secretController.text),
                  decoration: InputDecoration(
                    labelText: t.otp_secret,
                    border: const OutlineInputBorder(),
                  ),
                ),
              ),

              Padding(
                padding: const EdgeInsets.only(bottom: 12),
                child: DropdownButtonFormField<TOTPKind>(
                  initialValue: _kind,
                  items: [
                    DropdownMenuItem(
                      value: TOTPKind.rfc6238,
                      child: Text("RFC 6238"),
                    ),
                    DropdownMenuItem(
                      value: TOTPKind.custom,
                      child: Text(t.otp_type_custom),
                    ),
                  ],
                  decoration: InputDecoration(
                    labelText: t.display,
                    border: const OutlineInputBorder(),
                  ),
                  onChanged: (value) {
                    if (value != null) {
                      _kind = value;
                      setState(() {});
                    }
                  },
                ),
              ),

              Padding(
                padding: const EdgeInsets.only(bottom: 12),
                child: TextField(
                  controller: _urlController,
                  onEditingComplete: () => _onChanged(url: _urlController.text),
                  decoration: InputDecoration(
                    labelText: t.url,
                    border: const OutlineInputBorder(),
                  ),
                ),
              ),

              Padding(
                padding: const EdgeInsets.only(bottom: 12),
                child: DropdownButtonFormField<TOTPAlgorithm>(
                  isExpanded: true,
                  initialValue: _algorithm,
                  items: const [
                    DropdownMenuItem(
                      value: TOTPAlgorithm.sha1,
                      child: Text("SHA1"),
                    ),
                    DropdownMenuItem(
                      value: TOTPAlgorithm.sha256,
                      child: Text("SHA256"),
                    ),
                    DropdownMenuItem(
                      value: TOTPAlgorithm.sha512,
                      child: Text("SHA512"),
                    ),
                  ],
                  decoration: InputDecoration(
                    labelText: t.display,
                    border: const OutlineInputBorder(),
                  ),
                  onChanged: _customEnabled
                      ? (value) {
                          if (value != null) {
                            _onChanged(algorithm: value);
                          }
                        }
                      : null,
                ),
              ),

              Padding(
                padding: const EdgeInsets.only(bottom: 12),
                child: TextField(
                  enabled: _customEnabled,
                  controller: _periodController,
                  keyboardType: TextInputType.number,
                  inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                  onEditingComplete: () {
                    _onChanged(period: int.tryParse(_periodController.text));
                  },
                  decoration: InputDecoration(
                    labelText: t.time_step,
                    border: const OutlineInputBorder(),
                  ),
                ),
              ),

              Padding(
                padding: const EdgeInsets.only(bottom: 12),
                child: TextField(
                  enabled: _customEnabled,
                  controller: _digitsController,
                  keyboardType: TextInputType.number,
                  inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                  onEditingComplete: () {
                    _onChanged(
                      digits: int.tryParse(_digitsController.text) ?? 6,
                    );
                  },
                  decoration: InputDecoration(
                    labelText: t.otp_digits,
                    border: const OutlineInputBorder(),
                  ),
                ),
              ),

              if (_errorText != null)
                Align(
                  alignment: Alignment.centerLeft,
                  child: Text(
                    _errorText!,
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.error,
                    ),
                  ),
                ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () {
            widget.onResult(null);
          },
          child: Text(t.cancel),
        ),
        FilledButton(
          onPressed: () {
            widget.onResult(_parsed?.toUrl());
          },
          child: Text(t.save_settings),
        ),
      ],
    );
  }
}

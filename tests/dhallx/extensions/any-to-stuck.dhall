-- A non-payload argument leaves `Any/to` stuck (it still typechecks:
-- everything is a subtype of `Any`).
-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: Any/to Natural 1
Any/to Natural 1

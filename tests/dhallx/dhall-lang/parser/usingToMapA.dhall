-- RUN: %dhall --parse %lang/tests/parser/success/usingToMapA.dhall | FileCheck %s

-- CHECK: {{https://example\.com using toMap [{] Foo = "Bar" [}]}}

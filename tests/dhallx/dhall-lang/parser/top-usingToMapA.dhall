-- RUN: %dhall --parse %lang/tests/parser/success/usingToMapA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com using \(toMap [{] Foo = "Bar" [}]\)}}

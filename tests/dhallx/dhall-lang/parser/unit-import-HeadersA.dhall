-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/HeadersA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/foo using \(x\)}}

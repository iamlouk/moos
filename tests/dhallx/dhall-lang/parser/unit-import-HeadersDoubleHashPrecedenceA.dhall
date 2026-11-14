-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/HeadersDoubleHashPrecedenceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/foo using \(\./headers sha256:1111111111111111111111111111111111111111111111111111111111111111\)}}

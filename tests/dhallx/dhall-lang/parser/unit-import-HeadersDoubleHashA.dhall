-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/HeadersDoubleHashA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/foo using \(\./headers sha256:0000000000000000000000000000000000000000000000000000000000000000\) sha256:1111111111111111111111111111111111111111111111111111111111111111}}

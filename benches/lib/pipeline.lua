-- wrk 用: 深さ PIPELINE_DEPTH 本のリクエストを連結し 1 回の書き込みで送る（イシュー #1084）。
-- TechEmpower plaintext の pipelining 16 と同じ方式。外部コードは取り込まない。
local depth = tonumber(os.getenv("PIPELINE_DEPTH")) or 16
local req = nil

init = function(args)
  local r = {}
  for i = 1, depth do
    r[i] = wrk.format(nil, wrk.path)
  end
  req = table.concat(r)
end

request = function()
  return req
end

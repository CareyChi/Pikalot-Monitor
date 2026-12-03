-- 旧版服务没有运营商字段。仅回填名称中明确、且只匹配一个运营商的服务。
WITH classified AS (
    SELECT id,
        (name LIKE '%电信%' OR lower(name) LIKE '%china telecom%' OR lower(name) LIKE '%china_telecom%' OR lower(name) LIKE '%china-telecom%') AS ct,
        (name LIKE '%联通%' OR lower(name) LIKE '%china unicom%' OR lower(name) LIKE '%china_unicom%' OR lower(name) LIKE '%china-unicom%') AS cu,
        (name LIKE '%移动%' OR lower(name) LIKE '%china mobile%' OR lower(name) LIKE '%china_mobile%' OR lower(name) LIKE '%china-mobile%') AS cm
    FROM services WHERE operator = 'other'
)
UPDATE services
SET operator = CASE
    WHEN classified.ct THEN 'ct'
    WHEN classified.cu THEN 'cu'
    ELSE 'cm'
END
FROM classified
WHERE services.id = classified.id AND classified.ct + classified.cu + classified.cm = 1;

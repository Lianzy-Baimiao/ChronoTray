# 天气位置

在「设置 → 天气 → 天气来源」选择位置，点击「保存设置」后生效。

- **搜索城市** 支持城市、区县、拼音和组合名称。输入“深圳”可浏览全市各区，输入“深圳南山”或“Shenzhen Nanshan”可直接找到南山区。遇到同名区县，请按所属城市选择。
- **获取当地** 通过公网 IP 估计当前位置。服务只返回城市时，下拉列表会列出该市区县，按与估计位置的距离排序。已选中的同城区县会保留。代理或 VPN 可能让定位指向网络出口。

国内城市与区县优先查询内置的 [AreaCity 数据](https://github.com/xiangyuecn/AreaCity-JsSpider-StatsGov/releases/tag/2025.251231.260403)，使用区县中心的近似坐标。其余名称交给 [Open-Meteo](https://open-meteo.com/en/docs/geocoding-api) 搜索，数据来自 [GeoNames](https://www.geonames.org/)。

点击「获取当地」时，依次尝试 [IPWHOIS](https://ipwhois.io/documentation) 和 [GeoJS](https://www.geojs.io/docs/v1/endpoints/geo/)。设置中仅保存选定的位置名和坐标。

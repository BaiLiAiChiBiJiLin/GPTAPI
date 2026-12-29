using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using J = System.Collections.Generic.Dictionary<string,object>;

namespace GptApi
{
    partial class Shell : Window
    {
        static readonly CultureInfo AdminCulture = CultureInfo.InvariantCulture;

        static long AdminNumber(J obj, string field)
        {
            object raw;
            return obj.TryGetValue(field, out raw) ? Convert.ToInt64(raw, AdminCulture) : 0;
        }

        static long AdminAmount(string text)
        {
            decimal value;
            if (!Regex.IsMatch(text, @"\A(0|[1-9][0-9]{0,6})(\.[0-9]{1,6})?\z") ||
                !Decimal.TryParse(text, NumberStyles.AllowDecimalPoint, AdminCulture, out value) ||
                value > 1000000m)
                throw new ArgumentException("请输入 0 到 100 万美元的金额，最多六位小数，不加货币符号和千分位。");
            return (long)(value * 1000000m);
        }

        static string AdminUsd(long micros)
        {
            return "$" + (micros / 1000000m).ToString("#,##0.00####", AdminCulture);
        }

        static string AdminSummary(J u)
        {
            string plan = S(u,"budget_mode") == "monthly"
                ? "月度额度 " + AdminUsd(AdminNumber(u,"monthly_micros")) +
                    "   预留 " + AdminUsd(AdminNumber(u,"held_micros")) +
                    "   可用 " + AdminUsd(AdminNumber(u,"available_micros"))
                : "OpenAI 平台限额";
            return plan + "   本月估算 " + AdminUsd(AdminNumber(u,"spent_micros")) +
                "   待核账 " + AdminNumber(u,"pending_count") + " 笔\n请求 " + AdminNumber(u,"used") +
                "   生图 " + AdminNumber(u,"image_used") + "   " + (B(u,"key_bound") ? "已绑定专属 Key" : "未绑定专属 Key");
        }

        static void AdminAdd(Panel parent, params FrameworkElement[] items)
        {
            foreach (FrameworkElement item in items) {
                item.Margin = new Thickness(0, 4, 10, 5);
                parent.Children.Add(item);
            }
        }

        static WrapPanel AdminRow(params FrameworkElement[] items)
        {
            var row = new WrapPanel();
            AdminAdd(row, items);
            return row;
        }

        static StackPanel AdminContent(Window window, params FrameworkElement[] header)
        {
            var dock = new DockPanel { Margin = new Thickness(22, 14, 12, 14) };
            var top = new StackPanel();
            AdminAdd(top, header);
            DockPanel.SetDock(top, Dock.Top);
            dock.Children.Add(top);
            var main = new StackPanel();
            dock.Children.Add(new ScrollViewer {
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
                Content = main
            });
            window.Content = dock;
            return main;
        }

        static CheckBox AdminChoice(string label, bool value)
        {
            return new CheckBox { Content = label, IsChecked = value, MinWidth = 134,
                VerticalContentAlignment = VerticalAlignment.Center, Padding = new Thickness(4,0,0,0) };
        }

        PasswordBox AdminSecret(Window window)
        {
            var box = new PasswordBox { Padding = new Thickness(8), FontSize = 15,
                Background = paper, Foreground = ink, CaretBrush = ink, BorderBrush = edge };
            window.Closed += delegate { box.Clear(); };
            return box;
        }

        static string AdminPassword(PasswordBox field)
        {
            string value = field.Password;
            field.Clear();
            if (String.IsNullOrWhiteSpace(value) || value.Length < 8 || value.Length > 128)
                throw new ArgumentException("临时密码需 8 至 128 个字符，不能全为空格。");
            return value;
        }

        static string AdminKey(string value, bool mock)
        {
            if (!value.StartsWith(mock ? "mock-" : "sk-", StringComparison.Ordinal) ||
                value.StartsWith("sk-admin-",StringComparison.OrdinalIgnoreCase) ||
                !Regex.IsMatch(value, @"\A[a-zA-Z0-9_.-]{16,2048}\z"))
                throw new ArgumentException(mock ? "请使用模拟 Key。" : "请填写以 sk- 开头的专属 Key，不能使用组织管理密钥。");
            return value;
        }

        // One request per dialog. A failed write never retries automatically.
        async Task AdminRun(Window window, Func<Task> action)
        {
            var body = (UIElement)window.Content;
            if (!body.IsEnabled || !window.IsVisible) return;
            body.IsEnabled = false;
            try { await action(); }
            catch (Exception e) {
                if (window.IsVisible) {
                    string message = Regex.IsMatch(e.Message, @"(?:sk-|mock-)[a-z0-9_.-]", RegexOptions.IgnoreCase)
                        ? "请核对账号和专属 Key 后重试。" : e.Message;
                    MessageBox.Show(window, message, "GPT-API", MessageBoxButton.OK, MessageBoxImage.Warning);
                }
            }
            finally { body.IsEnabled = true; }
        }

        async Task AdminWrite(string path, J data)
        {
            try {
                var result = await Api(path, data) as J;
                if (result == null || !B(result,"ok")) throw new InvalidOperationException("未收到提交确认，请先刷新并核对结果。");
            }
            finally {
                data.Remove("member_key");
                data.Remove("password");
                data.Remove("ticket");
            }
        }

        static string AdminPath(J user)
        {
            return "users/" + Uri.EscapeDataString(S(user,"id"));
        }

        void ShowAdmin()
        {
            if (S(UserData,"role") != "admin") { Warn("仅管理员可以维护账号。"); return; }
            var w = PanelWindow("成员与权限", 880, 690);
            var search = Box();
            search.Width = 215;
            var status = Txt("", 13);
            var header = AdminRow(Txt("用户名或员工 ID"), search);
            var rows = AdminContent(w, header, status);
            var users = new J[0];
            Func<Task> refresh = null;
            Action render = delegate {
                rows.Children.Clear();
                foreach (var u in users.Where(x => (S(x,"username") + " " + S(x,"id"))
                    .IndexOf(search.Text.Trim(), StringComparison.OrdinalIgnoreCase) >= 0)) {
                    bool member = S(u,"role") == "member";
                    string state = !B(u,"enabled") ? "已停用" : (B(u,"must_change") ? "待改密" : "已启用");
                    var buttons = AdminRow(Btn("编辑权限", delegate { AdminEdit(w, u, refresh); }));
                    if (member) {
                        AdminAdd(buttons, Btn("重置密码", delegate { AdminReset(w, u, refresh); }));
                        if (B(session,"openai_admin") && B(u,"key_bound") && S(u,"budget_mode") == "platform")
                            AdminAdd(buttons, Btn("OpenAI 设置", delegate { AdminPlatform(w,u,refresh); }));
                    }
                    AdminAdd(rows, Txt(S(u,"username") + "    " + (member ? "成员" : "管理员") + " · " + state, 16, true),
                        Txt(AdminSummary(u),13), buttons, new Separator());
                }
                if (rows.Children.Count == 0) AdminAdd(rows, Txt("没有匹配的成员。"));
            };
            refresh = () => AdminRun(w, async delegate {
                users = new J[0];
                rows.Children.Clear();
                status.Text = "成员列表待同步";
                await RefreshSession();
                users = ((object[])await Api("users")).Cast<J>().ToArray();
                render();
                status.Text = (B(session,"mock") ? "模拟环境，请勿输入真实 Key。   " : "") +
                    "共 " + users.Length + " 人   ·   已同步 " + DateTime.Now.ToString("HH:mm:ss") +
                    "   ·   本月用量按 UTC 统计";
            });
            search.TextChanged += delegate { render(); };
            AdminAdd(header, Btn("刷新", async delegate { await refresh(); }),
                Btn("添加成员", delegate { AdminEdit(w,null,refresh); },true));
            w.Loaded += async delegate { await refresh(); };
            w.ShowDialog();
        }

        void AdminReset(Window owner, J user, Func<Task> refresh)
        {
            var w = PanelWindow("重置密码", 480, 330);
            w.Owner = owner;
            var password = AdminSecret(w);
            string name = S(user,"username");
            var save = Btn("重置密码", async delegate {
                await AdminRun(w, async delegate {
                    if (!Confirm("重置 " + name + " 的密码并注销其所有会话？")) return;
                    await AdminWrite(AdminPath(user) + "/reset", new J {
                        {"password",AdminPassword(password)}, {"revision",user["revision"]} });
                    w.Close();
                    await refresh();
                });
            }, true);
            AdminAdd(AdminContent(w), Txt(name + " 的临时密码",16,true), password,
                Txt("重置后该成员需要重新登录，并在下次登录时更改临时密码。",13), save);
            w.ShowDialog();
        }

        void AdminEdit(Window owner, J user, Func<Task> refresh)
        {
            bool create = user == null, mock = B(session,"mock"), managesKeys = B(session,"key_management");
            bool self = !create && S(user,"id") == S(UserData,"id");
            bool bound = !create && B(user,"key_bound");
            var w = PanelWindow(create ? "添加成员" : "编辑权限 · " + S(user,"username"),820,740);
            w.Owner = owner;
            var form = AdminContent(w);
            var name = Box(create ? "" : S(user,"username"));
            var password = AdminSecret(w);
            var enabled = AdminChoice("启用账号", create || B(user,"enabled"));
            if (create) {
                AdminAdd(form, Txt("用户名",14,true), name, Txt("临时密码 · 8 至 128 位，首次登录须修改",14,true), password);
            } else {
                var id = Box(S(user,"id"));
                id.IsReadOnly = true;
                AdminAdd(form, Txt("员工 ID",14,true), id, Txt(AdminSummary(user),13));
                if (!self) AdminAdd(form, enabled);
            }

            var key = AdminSecret(w);
            bool required = !self && !bound;
            if (managesKeys) {
                AdminAdd(form, Txt((mock ? "模拟专属 Key" : "OpenAI 专属 Key") +
                    (bound ? " · 留空保留原 Key" : required ? " · 必填" : " · 可稍后绑定"),14,true), key);
                if (mock) AdminAdd(form, Btn("生成模拟 Key", () => key.Password = "mock-" + Guid.NewGuid().ToString("N")));
                else AdminAdd(form, Txt("仅提交给团队服务器，不回显。请使用个人专属 Key，勿填写组织管理密钥。",13));
            } else AdminAdd(form, Txt("服务器未开启专属 Key 管理。"));
            var monthly = AdminChoice("使用工作台月度额度", !create && S(user,"budget_mode") == "monthly");
            var dollars = Box(create ? "0" : (AdminNumber(user,"monthly_micros") / 1000000m).ToString("0.######",AdminCulture));
            dollars.Width = 155;
            dollars.IsEnabled = monthly.IsChecked == true;
            monthly.Click += delegate { dollars.IsEnabled = monthly.IsChecked == true; };
            AdminAdd(form, AdminRow(monthly,dollars,Txt("美元 / 月 · 0 暂停调用",13)),
                Txt("不勾选时按 OpenAI 平台限额，工作台只统计用量。保存本页不会修改 OpenAI 平台设置。",13));

            var models = Arr(session,"models").Cast<J>().ToArray();
            var chat = models.Where(m => S(m,"kind") == "chat").OrderByDescending(m => B(m,"search")).FirstOrDefault();
            var image = models.FirstOrDefault(m => S(m,"kind") == "image");
            var checks = new Dictionary<string,CheckBox>();
            var modelGrid = new WrapPanel();
            var tools = AdminChoice("联网搜索", create ? chat != null && B(chat,"search") : B(user,"search"));
            var pictures = AdminChoice("生成图片", create ? image != null : B(user,"images"));
            foreach (var model in models) {
                string id = S(model,"id");
                var check = AdminChoice(S(model,"label"), create ? model == chat || model == image : Strings(user,"models").Contains(id));
                check.ToolTip = id;
                check.MinWidth = 211;
                checks.Add(id,check);
                AdminAdd(modelGrid,check);
            }
            Action updateTools = delegate {
                var selected = models.Where(m => checks[S(m,"id")].IsChecked == true);
                tools.IsEnabled = selected.Any(m => S(m,"kind") == "chat" && B(m,"search"));
                pictures.IsEnabled = selected.Any(m => S(m,"kind") == "image");
                if (!tools.IsEnabled) tools.IsChecked = false;
                if (!pictures.IsEnabled) pictures.IsChecked = false;
            };
            foreach (var c in checks.Values) c.Click += delegate { updateTools(); };
            updateTools();
            AdminAdd(form, AdminRow(Txt("可用模型",15,true),
                Btn("全选", delegate { foreach (var c in checks.Values) c.IsChecked = true; updateTools(); }),
                Btn("清空", delegate { foreach (var c in checks.Values) c.IsChecked = false; updateTools(); })),
                modelGrid, Txt("工具权限 · 需先选择支持该工具的模型",14,true), AdminRow(tools,pictures));

            string[] operations = {"browser","desktop","screenshot","files","terminal","install","delete"};
            string[] labels = {"浏览器操作","电脑桌面操作","屏幕截图","项目文件读写","终端命令执行","软件安装","删除文件"};
            var grants = new WrapPanel();
            var rights = operations.Select((op,i) => AdminChoice(labels[i],create || Strings(user,"operations").Contains(op))).ToArray();
            AdminAdd(grants, rights);
            AdminAdd(form,Txt("电脑操作权限",15,true),grants);

            var save = Btn(create ? "创建成员" : "保存更改", async delegate {
                await AdminRun(w, async delegate {
                    bool rotate;
                    using (var value = key.SecurePassword) rotate = value.Length > 0;
                    if (rotate && bound && !Confirm("确认替换 " + name.Text + " 的专属 Key？")) return;
                    if (!create && !self && B(user,"enabled") && enabled.IsChecked != true &&
                        !Confirm("停用 " + name.Text + " 并注销其所有会话？")) return;
                    var data = new J {
                        {"budget_mode",monthly.IsChecked == true ? "monthly" : "platform"},
                        {"monthly_micros",monthly.IsChecked == true ? AdminAmount(dollars.Text) : 0},
                        {"models",checks.Where(pair => pair.Value.IsChecked == true).Select(pair => pair.Key).ToArray()},
                        {"operations",operations.Where((op,i) => rights[i].IsChecked == true).ToArray()},
                        {"search",tools.IsChecked == true}, {"images",pictures.IsChecked == true}
                    };
                    if (rotate || required) {
                        string value = key.Password;
                        key.Clear();
                        data["member_key"] = AdminKey(value,mock);
                    }
                    if (create) {
                        data["username"] = name.Text.Trim();
                        data["password"] = AdminPassword(password);
                    } else {
                        data["enabled"] = self || enabled.IsChecked == true;
                        data["revision"] = user["revision"];
                    }
                    await AdminWrite(create ? "users" : AdminPath(user), data);
                    w.Close();
                    await refresh();
                });
            },true);
            save.IsEnabled = !required || managesKeys;
            AdminAdd(form,AdminRow(save,Btn("取消", w.Close)));
            w.ShowDialog();
        }

        void AdminPlatform(Window owner, J user, Func<Task> refresh)
        {
            var w = PanelWindow("OpenAI 设置 · " + S(user,"username"), 620, 555);
            w.Owner = owner;
            string path = AdminPath(user) + "/openai-key/";
            string expected = "GPT-API-" + S(user,"username");
            var main = AdminContent(w, Txt((B(session,"mock") ? "模拟环境。 " : "") +
                "仅管理名称为 " + expected + " 且脱敏特征唯一匹配的专属 Key。工作台权限需另行设置。",13));
            var fields = new StackPanel();
            var read = Btn("读取当前设置", async delegate {
                await AdminRun(w, async delegate {
                    fields.Children.Clear();
                    DateTime deadline = DateTime.UtcNow.AddMinutes(5);
                    var result = (J)await Api(path + "inspect", new { revision = user["revision"] });
                    var ticket = S(result,"ticket");
                    string tracking = S(result,"key_id");
                    result.Remove("ticket");
                    if (S(result,"name") != expected || String.IsNullOrWhiteSpace(ticket) ||
                        String.IsNullOrWhiteSpace(tracking) || Regex.IsMatch(tracking, "sk-", RegexOptions.IgnoreCase))
                        throw new InvalidOperationException("无法核对员工 Key，请核实绑定和命名。");
                    if (result["expires_at"] != null) {
                        DateTime expires = DateTimeOffset.FromUnixTimeSeconds(AdminNumber(result,"expires_at")).UtcDateTime;
                        if (expires < deadline) deadline = expires;
                    }
                    if (!B(result,"active") || deadline <= DateTime.UtcNow)
                        throw new InvalidOperationException("Key 已停用或已过期。");
                    string existing = result["limit_cents"] == null ? "未设置" :
                        AdminUsd(AdminNumber(result,"limit_cents") * 10000L) + (B(result,"enforcing") ? " · 硬限额" : " · 未强制执行");
                    var permission = new ComboBox { ItemsSource = new [] {"保留当前权限","仅写入 Responses",
                        "写入 Responses 和模型请求（包括生图、语音、向量等）","全部只读（无法对话或生图）"}, SelectedIndex = 0 };
                    var limit = new ComboBox { ItemsSource = new [] {"保留当前限额","设置每月硬限额（美元）","移除每月限额"}, SelectedIndex = 0 };
                    var amount = Box();
                    amount.IsEnabled = false;
                    limit.SelectionChanged += delegate { amount.IsEnabled = limit.SelectedIndex == 1; };
                    var save = Btn("核对并提交", async delegate {
                        await AdminRun(w, async delegate {
                            if (permission.SelectedIndex == 0 && limit.SelectedIndex == 0)
                                throw new ArgumentException("请至少选择一项修改。");
                            var data = new J { {"revision", user["revision"]} };
                            string changes = Convert.ToString(permission.SelectedItem) + "\n" + Convert.ToString(limit.SelectedItem);
                            if (permission.SelectedIndex > 0)
                                data["permissions"] = new [] {"responses","model_requests","read_only"}[permission.SelectedIndex - 1];
                            if (limit.SelectedIndex == 2) data["limit_cents"] = null;
                            if (limit.SelectedIndex == 1) {
                                long micros = AdminAmount(amount.Text);
                                if (micros < 10000 || !Regex.IsMatch(amount.Text, @"\A[0-9]+(\.[0-9]{1,2})?\z"))
                                    throw new ArgumentException("月度硬限额至少 0.01 美元，最多两位小数。");
                                data["limit_cents"] = micros / 10000;
                                changes += " " + AdminUsd(micros);
                            }
                            if (!Confirm("确认修改 " + expected + " 的平台设置？\n" + tracking + "\n" + changes)) return;
                            fields.Children.Clear();
                            if (deadline <= DateTime.UtcNow || String.IsNullOrEmpty(ticket))
                                throw new InvalidOperationException("核对已超时，请重新读取。");
                            data["ticket"] = ticket;
                            ticket = null;
                            try { await AdminWrite(path + "apply",data); }
                            catch { throw new InvalidOperationException("提交结果未确认，请先核实平台状态，不要重复提交。"); }
                            AdminAdd(fields, Txt("已提交。请重新读取限额，并在 OpenAI 平台核对 Key 权限。",14,true));
                            await refresh();
                        });
                    },true);
                    AdminAdd(fields, Txt(expected + "   ·   " + tracking,15,true),Txt("当前每月限额    " + existing),
                        Txt("选择新权限",14,true),permission,Txt("选择新限额",14,true),limit,amount,
                        Txt("修改会影响此 Key 的所有使用者。5 分钟内有效，到期需重新读取。",13),save);
                });
            });
            AdminAdd(main, read, fields);
            w.ShowDialog();
        }

        void ShowUsage()
        {
            bool admin = S(UserData,"role") == "admin";
            var w = PanelWindow(admin ? "团队用量" : "我的用量", 990, 710);
            var mine = Txt("",13);
            var from = Box();
            var to = Box();
            from.Width = to.Width = 116;
            var model = new ComboBox { Width = 175, IsEditable = true, ItemsSource =
                Arr(session,"models").Cast<J>().Select(m => S(m,"id")).ToArray() };
            var member = new ComboBox { Width = 150, SelectedValuePath = "Tag" };
            var filter = AdminRow(Txt("日期"),from,Txt("至"),to,Txt("模型"),model);
            if (admin) AdminAdd(filter,Txt("成员"),member);
            var totals = Txt("",14,true);
            var actions = new WrapPanel();
            var layout = new DockPanel { Margin = new Thickness(20,14,18,20) };
            var top = new StackPanel();
            AdminAdd(top, mine, Txt("日期格式 YYYY-MM-DD（UTC），留空默认本月。费用为估算值，用量不明的请求需核账。",13),
                filter,actions,totals);
            DockPanel.SetDock(top,Dock.Top);
            layout.Children.Add(top);
            var table = new DataGrid { IsReadOnly = true, CanUserAddRows = false, CanUserDeleteRows = false,
                HeadersVisibility = DataGridHeadersVisibility.Column, GridLinesVisibility = DataGridGridLinesVisibility.Horizontal,
                RowHeight = 32, ColumnHeaderHeight = 34, EnableRowVirtualization = true, MinColumnWidth = 68 };
            layout.Children.Add(table);
            w.Content = layout;
            var rows = new J[0];
            Func<Task> load = () => AdminRun(w,async delegate {
                rows = new J[0];
                table.ItemsSource = null;
                totals.Text = "暂无查询结果";
                await RefreshSession();
                mine.Text = "本人   " + AdminSummary(UserData);
                string id = member.SelectedValue as string ?? "";
                if (admin) {
                    var people = ((object[])await Api("users")).Cast<J>();
                    member.Items.Clear();
                    member.Items.Add(new ComboBoxItem { Content = "全部成员", Tag = "" });
                    foreach (var person in people) member.Items.Add(new ComboBoxItem {
                        Content = S(person,"username"), Tag = S(person,"id") });
                    member.SelectedValue = id;
                    if (member.SelectedIndex < 0) { member.SelectedIndex = 0; id = ""; }
                }
                string query = "usage?from=" + Uri.EscapeDataString(from.Text.Trim()) + "&to=" +
                    Uri.EscapeDataString(to.Text.Trim()) + "&model=" + Uri.EscapeDataString(model.Text.Trim());
                if (admin && id != "") query += "&user_id=" + Uri.EscapeDataString(id);
                var result = (J)await Api(query);
                from.Text = S(result,"from");
                to.Text = S(result,"to");
                rows = Arr(result,"rows").Cast<J>().ToArray();
                Func<string,long> total = name => rows.Sum(r => AdminNumber(r,name));
                totals.Text = (rows.Length == 0 ? "无匹配记录   " : "") + "请求 " + total("requests") +
                    "   估算 " + AdminUsd(total("cost_micros")) + "   待核账 " + total("pending_count") +
                    "   输入 / 输出 Token  " + total("input_tokens") + " / " + total("output_tokens") +
                    "   联网 " + total("searches") + "   生图 " + total("images");
                table.ItemsSource = rows.Select(r => new {
                    日期 = S(r,"date"), 账号 = S(r,"username"), 模型 = S(r,"model"),
                    估算 = AdminNumber(r,"requests") == AdminNumber(r,"unknown") ? "待核对" : AdminUsd(AdminNumber(r,"cost_micros")),
                    请求 = AdminNumber(r,"requests"), 待核账 = AdminNumber(r,"pending_count"),
                    输入 = AdminNumber(r,"input_tokens"), 输出 = AdminNumber(r,"output_tokens"),
                    缓存 = AdminNumber(r,"cached_tokens"), 联网 = AdminNumber(r,"searches"),
                    生图 = AdminNumber(r,"images"), 失败 = AdminNumber(r,"failed"), 中断 = AdminNumber(r,"interrupted"),
                    缺少用量 = AdminNumber(r,"missing_usage"), 费用未知 = AdminNumber(r,"unknown"),
                    价格版本 = S(r,"price_version"), 来源 = S(r,"source")
                }).ToArray();
            });
            AdminAdd(actions, Btn("查询",async delegate { await load(); },true),
                Btn("重置筛选", async delegate {
                    from.Clear(); to.Clear(); model.Text = ""; member.SelectedIndex = 0;
                    await load();
                }));
            if (admin) AdminAdd(actions,
                Btn("待核账",delegate { AdminPending(w, load); }),
                Btn("导出本次查询",delegate { AdminExport(w, rows); }));
            w.Loaded += async delegate { await load(); };
            w.ShowDialog();
        }

        static string AdminCsv(string value)
        {
            string trimmed = value.TrimStart();
            if ((trimmed.Length > 0 && "=+-@＝＋－＠".Contains(trimmed[0])) ||
                (value.Length > 0 && "\r\n\t".Contains(value[0]))) value = "'" + value;
            return "\"" + value.Replace("\"","\"\"") + "\"";
        }

        void AdminExport(Window w, J[] rows)
        {
            if (S(UserData,"role") != "admin" || rows.Length == 0) { Warn("请先查询用量。"); return; }
            var dialog = new Microsoft.Win32.SaveFileDialog { FileName = "GPT-API用量-" + DateTime.UtcNow.ToString("yyyy-MM-dd"),
                Filter = "CSV 表格|*.csv", DefaultExt = ".csv", AddExtension = true };
            if (dialog.ShowDialog(w) != true) return;
            const string header = "date,user_id,username,model,source,requests,failed,interrupted,input_tokens,output_tokens," +
                "cached_tokens,searches,images,cost_micros,unknown,missing_usage,price_version,pending_count,pending_micros";
            string[] keys = header.Split(',');
            try {
                using (var writer = new System.IO.StreamWriter(dialog.FileName,false,new System.Text.UTF8Encoding(true))) {
                    writer.WriteLine(header);
                    foreach (var r in rows) {
                        writer.WriteLine(String.Join(",",keys.Select(k => {
                            if ((k.EndsWith("_tokens",StringComparison.Ordinal) && AdminNumber(r,"requests") == AdminNumber(r,"missing_usage")) ||
                                (k == "cost_micros" && AdminNumber(r,"requests") == AdminNumber(r,"unknown"))) return "";
                            return AdminCsv(S(r,k));
                        })));
                    }
                }
            }
            catch { Warn("导出失败，请检查保存路径和写入权限。"); }
        }

        void AdminPending(Window owner, Func<Task> refresh)
        {
            var w = PanelWindow("待核账",830,630);
            w.Owner = owner;
            var header = AdminRow(Txt("所有日期和成员，不受用量筛选影响。请先核对供应商账单。",13));
            var list = AdminContent(w,header);
            Func<Task> load = null;
            load = async delegate {
                list.Children.Clear();
                var items = ((object[])await Api("billing/pending")).Cast<J>().ToArray();
                if (items.Length == 0) AdminAdd(list,Txt("暂无待核账请求。"));
                foreach (var charge in items) {
                    bool monthly = S(charge,"budget_mode") == "monthly";
                    long held = AdminNumber(charge,"hold_micros");
                    string label = S(charge,"username") + "    " + S(charge,"date") + "    " + S(charge,"model");
                    var id = Box(S(charge,"request_id"));
                    id.IsReadOnly = true;
                    var amount = Box();
                    amount.Width = 135;
                    var save = Btn("核对并记账",async delegate {
                        await AdminRun(w,async delegate {
                            long micros = AdminAmount(amount.Text);
                            string hint = micros == 0 ? "将按零费用记账。" :
                                (monthly && micros > held ? "金额超出预留，可能超出月度额度。" : "");
                            if (!Confirm(label + "\n请求 ID  " + id.Text + "\n已核对账单，确认记录 " + AdminUsd(micros) +
                                "？\n" + hint + "提交后无法撤销。")) return;
                            await AdminWrite("billing/reconcile", new J { {"user_id",charge["user_id"]},
                                {"request_id",charge["request_id"]}, {"cost_micros",micros} });
                            list.Children.Clear();
                            await refresh();
                            await load();
                        });
                    },true);
                    AdminAdd(list,Txt(label,15,true),id,AdminRow(
                        Txt(monthly ? "预留 " + AdminUsd(held) : "平台限额 · 仅统计"), Txt("实付美元"),amount,save),new Separator());
                }
            };
            AdminAdd(header, Btn("刷新",async delegate { await AdminRun(w,load); }));
            w.Loaded += async delegate { await AdminRun(w,load); };
            w.ShowDialog();
        }
    }
}

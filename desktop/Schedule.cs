using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using J=System.Collections.Generic.Dictionary<string,object>;

namespace GptApi {
partial class Shell : Window {
    // Local wall-clock times preserve the chosen hour across daylight saving.
    // Nothing here can invoke a model, command, computer action or MCP tool.
    public sealed class ScheduledCheck {
        public string Title, Model, Marker;
        public int Kind, Period;
        public long First, Next, Threshold;
        public bool Enabled, Unread;
        public List<string> History = new List<string>();
        public long After(long now) {
            if(Period==0) return 0;
            if(First>now) return First;
            long every=Period==1 ? TimeSpan.TicksPerHour : TimeSpan.TicksPerDay*(Period==2 ? 1 : 7);
            return First+((now-First)/every+1)*every;
        }
    }
    string ScheduleFile { get { return schedulePersonal ? "reminders" : "schedules"; } }
    static readonly string[] ScheduleKinds={"定时提醒","本月用量摘要","月估算费用达到阈值","待核账达到阈值","模型权限检查","账号权限变化"};
    static readonly string[] SchedulePeriods={"仅一次","每小时","每天","每周"};
    List<ScheduledCheck> schedules;
    DispatcherTimer scheduleTimer;
    CancellationTokenSource scheduleReading;
    string scheduleUser="", scheduleTeam="", scheduleError="";
    Action scheduleRefresh;
    Window scheduleWindow;
    int scheduleEpoch;
    bool schedulePersonal;
    bool ScheduleActive(int epoch) {
        return scheduleEpoch==epoch && schedules!=null && scheduleUser!="" &&
            schedulePersonal==PersonalMode &&
            scheduleUser==S(UserData,"id") && S(session,"instance_id")==scheduleTeam &&
            B(UserData,"enabled") && !B(UserData,"must_change");
    }
    void StopSchedules() {
        scheduleEpoch++;
        if(scheduleTimer!=null){scheduleTimer.Stop();scheduleTimer.Tick-=ScheduleTick;scheduleTimer=null;}
        if(scheduleReading!=null){scheduleReading.Cancel();scheduleReading=null;}
        scheduleRefresh=null;
        if(scheduleWindow!=null){scheduleWindow.Close();scheduleWindow=null;}
        schedules=null;
        scheduleUser=scheduleTeam=scheduleError="";
        SetScheduleBadge(0);
    }
    void StartSchedules() {
        if(ScheduleActive(scheduleEpoch)){ScheduleDisplay();return;}
        StopSchedules();
        schedulePersonal=PersonalMode;
        scheduleUser=S(UserData,"id");
        scheduleTeam=S(session,"instance_id");
        if(scheduleUser=="" || scheduleTeam=="" || !B(UserData,"enabled") || B(UserData,"must_change"))return;
        try{
            var records=ReadPrivate<List<ScheduledCheck>>(ScheduleFile);
            if(records==null || records.Count>40 || records.Any(r=>r==null || r.History==null || r.Title==null ||
                (schedulePersonal && r.Kind!=0) ||
                r.Kind<0 || r.Kind>=ScheduleKinds.Length || r.Period<0 || r.Period>=SchedulePeriods.Length ||
                r.First<=0 || r.First>DateTime.MaxValue.Ticks || r.Next<0 || r.Next>DateTime.MaxValue.Ticks))
                throw new InvalidOperationException();
            schedules=records;
        }catch{
            scheduleError="无法读取本机任务，未覆盖原有记录。";
            return;
        }
        scheduleTimer=new DispatcherTimer {Interval=TimeSpan.FromSeconds(15)};
        scheduleTimer.Tick+=ScheduleTick;
        scheduleTimer.Start();
        ScheduleDisplay();
        ScheduleTick(null, EventArgs.Empty);
    }
    void ScheduleDisplay() {
        if(!ScheduleActive(scheduleEpoch))return;
        SetScheduleBadge(schedules.Count(t=>t.Unread));
        if(scheduleRefresh!=null)scheduleRefresh();
    }
    void ScheduleSave() {
        if(!ScheduleActive(scheduleEpoch))return;
        try{
            SavePrivate(ScheduleFile,schedules);
            scheduleError="";
        }catch{
            scheduleError="本机任务保存失败，已暂停检查。请检查存储空间后重新登录。";
            if(scheduleTimer!=null)scheduleTimer.Stop();
        }
        ScheduleDisplay();
    }
    static long ScheduleNumber(J o,string key) {
        long n;
        if(!long.TryParse(S(o,key),out n) || n<0)throw new InvalidOperationException();
        return n;
    }
    static string ScheduleUsd(long micros) {
        return "$"+(micros/1000000m).ToString("0.00####",CultureInfo.InvariantCulture);
    }
    static string ScheduleEvaluate(ScheduledCheck item,J snapshot,out bool alert,out string marker) {
        J user=Obj(snapshot,"user");
        if(!B(user,"enabled") || B(user,"must_change"))throw new InvalidOperationException();
        alert=true;
        marker=item.Marker;
        switch(item.Kind) {
            case 0: return "提醒时间已到 · "+item.Title;
            case 1:
                return "本月请求 "+ScheduleNumber(user,"used")+" 次，生图 "+ScheduleNumber(user,"image_used")+
                    " 次，估算 "+ScheduleUsd(ScheduleNumber(user,"spent_micros"))+"，待核账 "+ScheduleNumber(user,"pending_count")+" 笔。";
            case 2:
            case 3:
                bool spend=item.Kind==2;
                long count=ScheduleNumber(user, spend?"spent_micros":"pending_count");
                bool reached=count>=item.Threshold;
                marker=reached?"reached":"below";
                alert=reached && item.Marker!=marker;
                return (spend?"本月估算 "+ScheduleUsd(count):"待核账 "+count+" 笔")+
                    (reached?"，已达提醒阈值。":"，低于提醒阈值。");
            case 4:
                bool allowed=Strings(user,"models").Contains(item.Model) &&
                    Arr(snapshot,"models").OfType<J>().Any(m=>S(m,"id")==item.Model);
                marker=allowed?"allowed":"denied";
                alert=item.Marker==null?!allowed:item.Marker!=marker;
                return item.Model+(allowed?" 在可选模型中。":" 不在可选模型中。");
            case 5:
                var models=Strings(user,"models").OrderBy(x=>x,StringComparer.Ordinal).ToArray();
                var rights=Strings(user,"operations").OrderBy(x=>x,StringComparer.Ordinal).ToArray();
                marker=Json(new object[]{S(user,"role"),B(user,"search"),B(user,"images"),models,rights});
                alert=item.Marker!=null && item.Marker!=marker;
                return (alert?"权限已变化。":"权限未变化。")+"模型 "+models.Length+" 种，电脑权限 "+rights.Length+
                    " 项，联网"+(B(user,"search")?"开启":"关闭")+"，生图"+(B(user,"images")?"开启":"关闭")+"。";
            default: throw new InvalidOperationException();
        }
    }
    async void ScheduleTick(object sender,EventArgs e) {
        await ScheduleRead(null);
    }
    async Task ScheduleRead(ScheduledCheck test) {
        int epoch=scheduleEpoch;
        if(!ScheduleActive(epoch) || scheduleReading!=null || scheduleError!="")return;
        long now=DateTime.Now.Ticks;
        var due=schedules.Where(t=>(!schedulePersonal || t.Kind==0) &&
            (test==null ? t.Enabled && t.Next>0 && t.Next<=now : t==test)).ToList();
        if(due.Count==0)return;
        using(var cancel=new CancellationTokenSource(TimeSpan.FromSeconds(15))) {
            scheduleReading=cancel;
            try{
                ScheduleDisplay();
                J snapshot=null;
                if(!PersonalMode && due.Any(t=>t.Kind!=0)) {
                    try{
                        using(var response=await SendApi("session",null,cancel.Token)) {
                            var fresh=Parse(await response.Content.ReadAsStringAsync());
                            if(S(fresh,"instance_id")==scheduleTeam && S(Obj(fresh,"user"),"id")==scheduleUser) snapshot=fresh;
                        }
                    }catch{ /* Never persist server responses or errors in task history. */ }
                }
                if(!ScheduleActive(epoch))return;
                foreach(var item in due) {
                    if(!schedules.Contains(item) || (test==null && (!item.Enabled || item.Next>now)))continue;
                    string message,marker;
                    bool alert;
                    try { message=ScheduleEvaluate(item,item.Kind==0?session:snapshot,out alert,out marker); }
                    catch { message="未能确认登录或用量，请检查网络和账号。";marker=item.Marker;alert=true; }
                    item.History.Insert(0,new DateTime(now).ToString("yyyy-MM-dd HH:mm")+
                        (test==null?" · 定时 · ":" · 手动 · ")+message);
                    item.History=item.History.Take(8).ToList();
                    if(test!=null)continue;
                    item.Marker=marker;
                    item.Next=item.After(DateTime.Now.Ticks);
                    item.Enabled=item.Next>0;
                    item.Unread|=alert;
                }
                ScheduleSave();
            } finally {
                if(ReferenceEquals(scheduleReading,cancel)){
                    scheduleReading=null;
                    ScheduleDisplay();
                }
            }
        }
    }

    Button ScheduleLink(string text,Action action) {
        var b=Btn(text,action);
        b.Background=Brushes.Transparent;
        b.BorderBrush=Brushes.Transparent;
        b.Foreground=muted;
        b.Padding=new Thickness(8,5,8,5);
        b.Margin=new Thickness(0,1,0,1);
        return b;
    }
    TextBlock ScheduleIcon(string symbol,double size) {
        var icon=Txt(symbol,size);
        icon.FontFamily=new FontFamily("Segoe MDL2 Assets");
        icon.Foreground=muted;
        return icon;
    }
    DockPanel ScheduleField(string caption,FrameworkElement value) {
        var line=new DockPanel {MinHeight=44,Margin=new Thickness(9,0,7,0)};
        value.VerticalAlignment=VerticalAlignment.Center;
        var title=Txt(caption,13,true);
        DockIt(line,value,Dock.Right);
        line.Children.Add(title);
        return line;
    }
    Border ScheduleDivider() {
        return new Border {Background=edge,Height=1,Margin=new Thickness(12,0,12,0)};
    }
    static bool ScheduleAmount(int kind,string raw,out long threshold) {
        threshold=0;
        if(kind!=2 && kind!=3)return true;
        decimal value;
        if(!decimal.TryParse(raw.Trim(),NumberStyles.AllowDecimalPoint,CultureInfo.InvariantCulture,out value) ||
            value<=0 || value>1000000000000m)return false;
        if(kind==2)value*=1000000m;
        if(value!=decimal.Truncate(value) || value>1000000000000m)return false;
        threshold=(long)value;
        return true;
    }
    static string ScheduleSummary(ScheduledCheck item) {
        string detail=item.Kind==2 ? " "+ScheduleUsd(item.Threshold) : item.Kind==3 ? " "+item.Threshold+" 笔" :
            item.Kind==4 ? " "+item.Model : "";
        string when=item.Next==0?"已完成":(item.Enabled?"下次 ":"已暂停 · ")+
            new DateTime(item.Next).ToString("yyyy-MM-dd HH:mm",CultureInfo.InvariantCulture);
        return ScheduleKinds[item.Kind]+detail+"   ·   "+SchedulePeriods[item.Period]+"   ·   "+when;
    }
    static DateTime ScheduleDefaultTime(DateTime now) {
        var at=now.Date.AddHours(9);
        return at>now?at:at.AddDays(1);
    }
    // The editor is a modal layer inside the list. Timer refreshes only rebuild
    // the list below it, so typing or changing the schedule cannot lose a draft.
    Border ScheduleEditor(ScheduledCheck prior,Action<ScheduledCheck> close,int epoch) {
        bool edit=prior!=null;
        var now=DateTime.Now;
        var at=edit && prior.Next>now.Ticks ? new DateTime(prior.Next) : ScheduleDefaultTime(now);
        var content=new StackPanel();
        var top=new DockPanel {Margin=new Thickness(0,0,0,14)};
        var exit=ScheduleLink("×",()=>close(null));exit.ToolTip="关闭";exit.FontSize=17;
        DockIt(top,exit,Dock.Right);
        top.Children.Add(Txt(edit?"编辑定时任务":"设置定时任务",16,true));
        content.Children.Add(top);

        var text=Box(edit?prior.Title:"");
        text.Margin=new Thickness(0);text.BorderThickness=new Thickness(0);
        text.Padding=new Thickness(9,8,9,8);
        text.TextWrapping=TextWrapping.Wrap;text.AcceptsReturn=true;
        text.VerticalContentAlignment=VerticalAlignment.Top;text.Height=106;text.MaxLength=600;
        text.VerticalScrollBarVisibility=ScrollBarVisibility.Auto;
        var input=new Grid();
        input.Children.Add(text);
        var hint=Note("说明…");hint.FontSize=14;
        hint.IsHitTestVisible=false;hint.VerticalAlignment=VerticalAlignment.Top;hint.Margin=new Thickness(12,11,12,0);
        input.Children.Add(hint);
        var field=Card(input,paper,5,16);field.Margin=new Thickness(0,0,0,14);
        content.Children.Add(field);

        var common=new StackPanel();
        var repeat=Choice(SchedulePeriods,edit?prior.Period:2,i=>{});
        repeat.Width=86;repeat.BorderBrush=Brushes.Transparent;
        common.Children.Add(ScheduleField("重复",repeat));
        common.Children.Add(ScheduleDivider());
        string zone=TimeZoneInfo.Local.Id=="China Standard Time"?"中国时间":"本地时间";
        var hour=Choice(Enumerable.Range(0,24).Select(i=>i.ToString("00")).ToArray(),at.Hour,i=>{});
        var minute=Choice(Enumerable.Range(0,60).Select(i=>i.ToString("00")).ToArray(),at.Minute,i=>{});
        foreach(var picker in new[]{hour,minute}){picker.MinWidth=61;picker.Width=61;}
        hour.ToolTip="小时";minute.ToolTip="分钟";
        var clock=ScheduleField("时分",Row(hour,Txt(":"),minute));
        clock.Visibility=Visibility.Collapsed;
        var time=ScheduleLink("",()=>clock.Visibility=clock.Visibility==Visibility.Visible?Visibility.Collapsed:Visibility.Visible);
        time.Foreground=ink;time.ToolTip="更改时间";
        common.Children.Add(ScheduleField("时间",time));
        common.Children.Add(clock);
        content.Children.Add(Card(common,paper,2,16));

        var advanced=new StackPanel();
        var extra=Card(advanced,paper,2,14);
        extra.Visibility=Visibility.Collapsed;
        var toggle=ScheduleLink("",null);
        toggle.HorizontalAlignment=HorizontalAlignment.Left;
        toggle.Margin=new Thickness(0,7,0,5);
        Action<bool> reveal=open=>{
            extra.Visibility=open?Visibility.Visible:Visibility.Collapsed;
            toggle.Content=open?"高级   ﹀":"高级   ›";
        };
        toggle.Click+=delegate{reveal(extra.Visibility!=Visibility.Visible);};
        // One-off and weekly tasks need a visible start date.
        repeat.SelectionChanged+=delegate{
            if(repeat.SelectedIndex==0 || repeat.SelectedIndex==3)reveal(true);
        };
        reveal(edit && (prior.Period==0 || prior.Period==3 || prior.Kind!=0));
        content.Children.Add(toggle);
        var date=Box(at.ToString("yyyy-MM-dd",CultureInfo.InvariantCulture));date.Width=143;
        date.ToolTip="首次执行日期，格式为 yyyy-MM-dd";
        advanced.Children.Add(ScheduleField("开始日期",date));
        bool explicitDate=edit;
        date.TextChanged+=delegate{explicitDate=true;};
        Action refreshTime=()=>{
            if(hour.SelectedIndex<0 || minute.SelectedIndex<0)return;
            var h=hour.SelectedIndex;var m=minute.SelectedIndex;
            if(!explicitDate) {
                var local=DateTime.Now;
                var next=local.Date.AddHours(h).AddMinutes(m);
                if(next<=local)next=next.AddDays(1);
                date.Text=next.ToString("yyyy-MM-dd",CultureInfo.InvariantCulture);
                explicitDate=false;
            }
            time.Content=zone+"  "+h.ToString("00")+":"+m.ToString("00")+"   ﹀";
        };
        hour.SelectionChanged+=delegate{refreshTime();};minute.SelectionChanged+=delegate{refreshTime();};
        refreshTime();
        var kinds=PersonalMode?new[]{ScheduleKinds[0]}:ScheduleKinds;
        var kind=Choice(kinds,edit?prior.Kind:0,i=>{});
        var threshold=Box(edit && prior.Kind==2?(prior.Threshold/1000000m).ToString("0.######",CultureInfo.InvariantCulture):
            edit && prior.Kind==3?prior.Threshold.ToString(CultureInfo.InvariantCulture):"10");
        threshold.Width=124;
        var unit=Note("");
        var amount=ScheduleField("提醒阈值",Row(threshold,unit));
        var options=Arr(session,"models").OfType<J>().Select(o=>S(o,"id")).Where(x=>x!="").Distinct().ToList();
        if(edit && prior.Kind==4 && !string.IsNullOrEmpty(prior.Model) && !options.Contains(prior.Model))options.Add(prior.Model);
        var model=Choice(options.ToArray(),edit && prior.Kind==4?options.IndexOf(prior.Model):options.Count>0?0:-1,i=>{});
        model.MaxWidth=230;
        var modelLine=ScheduleField("选择模型",model);
        if(!PersonalMode){
            advanced.Children.Add(ScheduleDivider());
            advanced.Children.Add(ScheduleField("任务类型",kind));
            advanced.Children.Add(amount);advanced.Children.Add(modelLine);
            Action refreshKind=()=>{
                int k=kind.SelectedIndex;
                unit.Text=k==2?"美元":"笔";
                amount.Visibility=k==2||k==3?Visibility.Visible:Visibility.Collapsed;
                modelLine.Visibility=k==4?Visibility.Visible:Visibility.Collapsed;
            };
            kind.SelectionChanged+=delegate{refreshKind();};
            refreshKind();
        }
        content.Children.Add(extra);
        var status=Note("");status.Visibility=Visibility.Collapsed;
        Action<string> problem=message=>{status.Text=message;status.Visibility=Visibility.Visible;};
        content.Children.Add(status);
        var cancel=Btn("取消",()=>close(null));cancel.Background=soft;cancel.BorderThickness=new Thickness(0);
        var save=Btn(edit?"保存":"创建",()=>{
            if(!ScheduleActive(epoch) || scheduleError!=""){problem("任务已暂停，请重新登录后再试。");return;}
            if(scheduleReading!=null){problem("正在检查任务，请稍后重试。");return;}
            if(!edit && schedules.Count>=40){problem("每个账号最多保存 40 个任务。");return;}
            string title=text.Text.Trim();
            if(title=="" || title.Any(c=>Char.IsControl(c) && c!='\n' && c!='\r' && c!='\t')){problem("请填写有效的任务说明。");return;}
            DateTime day;
            if(!DateTime.TryParseExact(date.Text.Trim(),"yyyy-MM-dd",CultureInfo.InvariantCulture,DateTimeStyles.None,out day)){
                reveal(true);problem("请按 yyyy-MM-dd 填写开始日期。");return;
            }
            var first=day.AddHours(hour.SelectedIndex).AddMinutes(minute.SelectedIndex);
            var current=DateTime.Now;
            if(first<=current || first>current.AddYears(10) || TimeZoneInfo.Local.IsInvalidTime(first)){
                reveal(true);problem("请选择未来十年内有效的本地日期和时间。");return;
            }
            var item=new ScheduledCheck {Title=title,Kind=kind.SelectedIndex,Period=repeat.SelectedIndex,
                First=first.Ticks,Next=first.Ticks,Enabled=!edit || prior.Enabled || prior.Period==0 && prior.Next<=current.Ticks};
            if(item.Kind<0 || item.Kind>=kinds.Length || item.Period<0)return;
            if(!ScheduleAmount(item.Kind,threshold.Text,out item.Threshold)){
                reveal(true);problem(item.Kind==2?"请输入正数金额，最多六位小数，上限一百万美元。":"请输入正整数笔数。");return;
            }
            if(item.Kind==4){
                item.Model=model.SelectedItem as string;
                if(string.IsNullOrEmpty(item.Model)){reveal(true);problem("请选择模型。");return;}
            }
            if(edit){
                item.History=prior.History;item.Unread=prior.Unread;
            }
            if(edit && item.Kind==prior.Kind && (item.Kind!=4 || item.Model==prior.Model) && item.Threshold==prior.Threshold) {
                item.Marker=prior.Marker;
            }else if(item.Kind>=4){
                bool ignored;
                ScheduleEvaluate(item,session,out ignored,out item.Marker);
            }
            if(edit){
                int index=schedules.IndexOf(prior);
                if(index<0){problem("该任务已变更，请重新打开。");return;}
                schedules[index]=item;
            }else schedules.Add(item);
            ScheduleSave();
            if(scheduleError!=""){
                if(edit)schedules[schedules.IndexOf(item)]=prior;else schedules.Remove(item);
                problem(scheduleError);ScheduleDisplay();return;
            }
            close(item);
        },true);
        foreach(var b in new[]{cancel,save}) {b.Padding=new Thickness(16,8,16,8);}
        Action changed=()=>{
            save.IsEnabled=!string.IsNullOrWhiteSpace(text.Text);
            hint.Visibility=text.Text.Length==0?Visibility.Visible:Visibility.Collapsed;
        };
        text.TextChanged+=delegate{changed();};changed();
        var buttons=Row(cancel,save);
        buttons.HorizontalAlignment=HorizontalAlignment.Right;
        buttons.Margin=new Thickness(0,10,0,0);
        content.Children.Add(buttons);
        var dialog=Card(content,paper,20,21);
        dialog.MaxWidth=632;dialog.Margin=new Thickness(16);dialog.VerticalAlignment=VerticalAlignment.Center;
        var mask=new Border {Background=Hex("#92000000"),Child=new ScrollViewer {Content=dialog,
            VerticalContentAlignment=VerticalAlignment.Center,VerticalScrollBarVisibility=ScrollBarVisibility.Auto}};
        mask.PreviewKeyDown+=(s,e)=>{if(e.Key==Key.Escape){e.Handled=true;close(null);}};
        mask.Loaded+=delegate{text.Focus();text.CaretIndex=text.Text.Length;};
        return mask;
    }

    Grid SchedulePage(int epoch) {
        var grid=new Grid();
        var page=new DockPanel {Margin=new Thickness(26,22,26,18)};
        grid.Children.Add(page);
        var toolbar=new DockPanel {Margin=new Thickness(0,0,0,17)};
        DockIt(page,toolbar,Dock.Top);
        var list=new StackPanel();
        var scrollArea=new ScrollViewer {Content=list,VerticalScrollBarVisibility=ScrollBarVisibility.Auto};
        ScheduledCheck expanded=null;
        Border overlay=null;
        var query=Box();
        query.Padding=new Thickness(2);query.BorderThickness=new Thickness(0);
        query.Margin=new Thickness(4,2,4,2);
        var search=new Grid();search.Children.Add(query);
        var placeholder=Note("搜索");placeholder.Margin=new Thickness(8,0,0,0);placeholder.IsHitTestVisible=false;
        search.Children.Add(placeholder);
        var searchBox=new DockPanel();DockIt(searchBox,ScheduleIcon("\uE721",13),Dock.Left);searchBox.Children.Add(search);
        var find=Card(searchBox,paper,3,16);find.MaxWidth=196;find.Margin=new Thickness(6,3,5,3);
        find.Width=174;
        Action<ScheduledCheck> edit=prior=>{
            if(!ScheduleActive(epoch) || overlay!=null || scheduleError!="")return;
            overlay=ScheduleEditor(prior,after=>{
                if(overlay==null)return;
                grid.Children.Remove(overlay);overlay=null;page.IsEnabled=true;
                if(after!=null){
                    expanded=after;query.Clear();ScheduleDisplay();
                    foreach(FrameworkElement child in list.Children)if(child.Tag==expanded) {
                        var target=child;
                        target.Dispatcher.BeginInvoke(new Action(()=>target.BringIntoView()),DispatcherPriority.Loaded);
                    }
                }
            },epoch);
            page.IsEnabled=false;
            grid.Children.Add(overlay);
        };
        var create=Btn("＋  添加",()=>edit(null),true);
        DockIt(toolbar,create,Dock.Right);
        DockIt(toolbar,find,Dock.Right);
        toolbar.Children.Add(Txt("定时任务",21,true));
        var footer=new DockPanel {Margin=new Thickness(0,12,0,0)};
        var seen=ScheduleLink("全部已读",()=>{
            if(!ScheduleActive(epoch) || scheduleReading!=null)return;
            foreach(var task in schedules)task.Unread=false;
            ScheduleSave();
        });
        DockIt(footer,seen,Dock.Right);
        var status=Note("");
        footer.Children.Add(status);
        DockIt(page,footer,Dock.Bottom);
        var empty=new StackPanel {VerticalAlignment=VerticalAlignment.Center,Margin=new Thickness(8,0,8,35)};
        var clock=ScheduleIcon("\uE823",30);clock.HorizontalAlignment=HorizontalAlignment.Center;
        var caption=Txt("",17,true);caption.HorizontalAlignment=HorizontalAlignment.Center;
        var help=Note("");help.HorizontalAlignment=HorizontalAlignment.Center;help.TextAlignment=TextAlignment.Center;
        empty.Children.Add(clock);empty.Children.Add(caption);empty.Children.Add(help);
        var center=new Grid();center.Children.Add(scrollArea);center.Children.Add(empty);
        page.Children.Add(center);
        query.TextChanged+=delegate{ScheduleDisplay();};
        scheduleRefresh=()=>{
            if(!ScheduleActive(epoch))return;
            string needle=query.Text.Trim();
            bool editable=scheduleError=="" && scheduleReading==null;
            create.IsEnabled=editable && schedules.Count<40;
            seen.IsEnabled=editable;seen.Visibility=schedules.Any(t=>t.Unread)?Visibility.Visible:Visibility.Collapsed;
            placeholder.Visibility=query.Text.Length==0?Visibility.Visible:Visibility.Collapsed;
            status.Text=scheduleError!=""?scheduleError:scheduleReading!=null?"正在检查当前账号…":
                schedules.Count+" / 40   ·   登录并保持客户端运行时生效，不调用模型。";
            list.Children.Clear();
            foreach(var item in schedules.OrderByDescending(t=>t.Unread).ThenByDescending(t=>t.Enabled).ThenBy(t=>t.Next)){
                var summary=ScheduleSummary(item);
                if(needle!="" && (item.Title+" "+summary).IndexOf(needle,StringComparison.OrdinalIgnoreCase)<0)continue;
                bool open=expanded==item;
                var stack=new StackPanel();
                var control=ScheduleLink("",()=>{
                    expanded=expanded==item?null:item;
                    if(expanded==item && item.Unread && editable) {item.Unread=false;ScheduleSave();}
                    else ScheduleDisplay();
                });
                control.HorizontalContentAlignment=HorizontalAlignment.Stretch;
                control.Padding=new Thickness(8,7,8,7);
                var line=new DockPanel();
                var glyph=ScheduleIcon(open?"\uE70D":"\uE76C",12);
                DockIt(line,glyph,Dock.Right);
                var state=Note("●");state.Foreground=item.Unread?accent:muted;state.FontSize=10;
                state.Opacity=item.Unread?1:0;state.Margin=new Thickness(2,0,8,0);
                DockIt(line,state,Dock.Left);
                var copy=new StackPanel();
                var title=Txt(item.Title.Replace("\r"," ").Replace("\n"," "),14,true);
                title.TextWrapping=TextWrapping.NoWrap;title.TextTrimming=TextTrimming.CharacterEllipsis;
                title.Margin=new Thickness(4,2,4,2);title.ToolTip=item.Title;
                if(!item.Enabled)title.Foreground=muted;
                var note=Note(summary);note.Margin=new Thickness(4,1,4,2);
                copy.Children.Add(title);copy.Children.Add(note);
                line.Children.Add(copy);control.Content=line;stack.Children.Add(control);
                if(open){
                    stack.Children.Add(ScheduleDivider());
                    if(item.Title.Length>40 || item.Title.Contains("\n")){
                        var detail=Txt(item.Title,13);
                        detail.Margin=new Thickness(16,10,16,3);
                        stack.Children.Add(detail);
                    }
                    var buttons=new WrapPanel {Margin=new Thickness(8,5,8,2),IsEnabled=editable};
                    buttons.Children.Add(ScheduleLink("编辑",()=>edit(item)));
                    buttons.Children.Add(ScheduleLink("立即测试",async ()=>{if(ScheduleActive(epoch))await ScheduleRead(item);}));
                    if(item.Next>0)buttons.Children.Add(ScheduleLink(item.Enabled?"暂停":"恢复",()=>{
                        if(!ScheduleActive(epoch))return;
                        long now=DateTime.Now.Ticks;
                        if(!item.Enabled && item.Next<=now){
                            if(item.Period==0){edit(item);return;}
                            item.Next=item.After(now);
                        }
                        item.Enabled=!item.Enabled;
                        ScheduleSave();
                    }));
                    buttons.Children.Add(ScheduleLink("删除",()=>{
                        if(!ScheduleActive(epoch) || !Confirm("删除任务和本机记录？\n"+item.Title) || !ScheduleActive(epoch))return;
                        expanded=null;schedules.Remove(item);ScheduleSave();
                    }));
                    stack.Children.Add(buttons);
                    var records=Box(item.History.Count==0?"尚无运行记录":string.Join("\n",item.History));
                    records.IsReadOnly=true;records.IsUndoEnabled=false;records.MaxHeight=180;
                    records.FontSize=12;records.TextWrapping=TextWrapping.Wrap;
                    records.BorderThickness=new Thickness(0);records.Background=Brushes.Transparent;
                    records.Foreground=muted;records.Margin=new Thickness(13,0,13,8);
                    records.VerticalScrollBarVisibility=ScrollBarVisibility.Auto;
                    stack.Children.Add(records);
                }
                var card=Card(stack,paper,3,14);
                card.Tag=item;card.Margin=new Thickness(0,0,4,8);
                list.Children.Add(card);
            }
            empty.Visibility=list.Children.Count==0?Visibility.Visible:Visibility.Collapsed;
            caption.Text=needle!=""?"没有匹配的任务":"还没有定时任务";
            help.Text=needle!=""?"换个关键词试试。":PersonalMode?"点右上角「添加」，在这台电脑上创建提醒。":"点右上角「添加」设置提醒，或在高级选项中检查用量和权限。";
        };
        scheduleRefresh();
        return grid;
    }

    void ShowSchedules() {
        if(!ScheduleActive(scheduleEpoch))StartSchedules();
        if(!ScheduleActive(scheduleEpoch)){Warn(scheduleError!=""?scheduleError:"请重新登录。");return;}
        var win=scheduleWindow=PanelWindow("定时任务",850,692);
        win.Content=SchedulePage(scheduleEpoch);
        win.Closed+=delegate{ if(scheduleWindow==win){scheduleWindow=null;scheduleRefresh=null;} };
        win.ShowDialog();
    }
}
}
